use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

use crate::spectrum::{Bar, FPS, Listener, Spectrum};
use crate::{clock, config};

// QML hands over everything received so far on every frame, so each answer has to stay short.
const ANSWER: Duration = Duration::from_secs(2);
const LINGER: Duration = Duration::from_secs(3);
const LONGEST_REQUEST: usize = 8192;
const FEWEST_BARS: usize = 4;
const MOST_BARS: usize = 192;
const HIGHEST_LEVEL: f64 = 63.0;

type Frames = Arc<HashMap<usize, String>>;

#[derive(Default)]
struct Watched {
    listener: Listener,
    viewers: HashMap<usize, usize>,
    ticking: bool,
}

pub struct Feed {
    token: String,
    endpoint: Mutex<String>,
    watched: Mutex<Watched>,
    frames: watch::Sender<Frames>,
    listening: watch::Sender<bool>,
}

fn encoded(bars: &[Bar]) -> String {
    let height = |share: f64| char::from(b'0' + (share * HIGHEST_LEVEL).round_ties_even() as u8);
    bars.iter().map(|bar| height(bar.level)).chain(bars.iter().map(|bar| height(bar.cap))).chain(['\n']).collect()
}

fn write_private(text: &str) -> io::Result<()> {
    let path = config::visualizer_path();
    let partial = path.with_extension("tmp");
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&partial)?
        .write_all(text.as_bytes())?;
    std::fs::rename(partial, path)
}

fn same(one: &str, other: &str) -> bool {
    one.len() == other.len() && one.bytes().zip(other.bytes()).fold(0, |seen, (one, other)| seen | (one ^ other)) == 0
}

async fn refuse(stream: &mut TcpStream, status: &str, why: &str) -> io::Result<()> {
    let body = if why.is_empty() { String::new() } else { format!("{why}\n") };
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n", body.len());
    stream.write_all(format!("{head}Connection: close\r\n\r\n{body}").as_bytes()).await
}

async fn request_path(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read_buf(&mut head).await.ok()? == 0 || head.len() > LONGEST_REQUEST {
            return None;
        }
    }
    let mut words = std::str::from_utf8(&head).ok()?.split(' ');
    let is_get = words.next() == Some("GET");
    Some(words.next().filter(|_| is_get).unwrap_or("").to_string())
}

impl Feed {
    pub fn new() -> Arc<Self> {
        let mut secret = [0; 18];
        getrandom::fill(&mut secret).expect("the system gives random bytes");
        Arc::new(Self {
            token: URL_SAFE_NO_PAD.encode(secret),
            endpoint: Mutex::default(),
            watched: Mutex::default(),
            frames: watch::Sender::default(),
            listening: watch::Sender::new(false),
        })
    }

    pub fn listening(&self) -> watch::Receiver<bool> {
        self.listening.subscribe()
    }

    fn watched(&self) -> MutexGuard<'_, Watched> {
        self.watched.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub async fn serve(self: Arc<Self>) -> io::Result<()> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let endpoint = format!("http://127.0.0.1:{port}/{}\n", self.token);
        write_private(&endpoint)?;
        *self.endpoint.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = endpoint;
        clock::info(format!("visualizer on port {port}"));
        loop {
            let (stream, _) = listener.accept().await?;
            tokio::spawn(Arc::clone(&self).answer(stream));
        }
    }

    pub fn close(&self) {
        self.watched().listener.stop();
        let endpoint = self.endpoint.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if std::fs::read_to_string(config::visualizer_path()).is_ok_and(|written| written == *endpoint) {
            let _ = std::fs::remove_file(config::visualizer_path());
        }
    }

    async fn answer(self: Arc<Self>, mut stream: TcpStream) {
        let Ok(Some(path)) = timeout(Duration::from_secs(5), request_path(&mut stream)).await else { return };
        let wanted = path.strip_prefix('/').and_then(|path| path.split_once('/'));
        let Some((_, bars)) = wanted.filter(|(token, bars)| same(token, &self.token) && !bars.contains('/')) else {
            let _ = refuse(&mut stream, "403 Forbidden", "").await;
            return;
        };
        let Ok(bars) = bars.parse::<i64>() else {
            let _ = refuse(&mut stream, "400 Bad Request", "bars must be a number").await;
            return;
        };
        let bars = bars.clamp(FEWEST_BARS as i64, MOST_BARS as i64) as usize;
        let _ = self.show(&mut stream, bars).await;
    }

    async fn show(self: &Arc<Self>, stream: &mut TcpStream, bars: usize) -> io::Result<()> {
        let feed = Arc::clone(self);
        let joined = tokio::task::spawn_blocking(move || feed.join(bars)).await;
        let shown = match joined.unwrap_or(Err("the visualizer failed")) {
            Err(why) => refuse(stream, "503 Service Unavailable", why).await,
            Ok(()) => self.stream(stream, bars).await,
        };
        self.leave(bars);
        shown
    }

    fn join(self: Arc<Self>, bars: usize) -> Result<(), &'static str> {
        let mut watched = self.watched();
        *watched.viewers.entry(bars).or_default() += 1;
        if watched.listener.died() {
            watched.listener.stop();
        }
        if !watched.listener.started() {
            watched.listener.start()?;
            clock::info("visualizer listening to the speaker output");
            self.listening.send_replace(true);
        }
        if !std::mem::replace(&mut watched.ticking, true) {
            let feed = Arc::clone(&self);
            tokio::runtime::Handle::current().spawn(feed.tick());
        }
        Ok(())
    }

    fn leave(self: &Arc<Self>, bars: usize) {
        let mut watched = self.watched();
        if let Some(viewers) = watched.viewers.get_mut(&bars) {
            *viewers -= 1;
        }
        watched.viewers.retain(|_, viewers| *viewers > 0);
    }

    async fn stream(&self, stream: &mut TcpStream, bars: usize) -> io::Result<()> {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=us-ascii\r\nCache-Control: no-store\r\n";
        stream.write_all(format!("{head}Connection: close\r\n\r\n").as_bytes()).await?;
        let (mut frames, ends) = (self.frames.subscribe(), Instant::now() + ANSWER);
        while Instant::now() < ends && *self.listening.borrow() {
            if timeout(Duration::from_secs(1), frames.changed()).await.is_err() {
                continue;
            }
            let frame = frames.borrow_and_update().get(&bars).cloned();
            if let Some(frame) = frame {
                stream.write_all(frame.as_bytes()).await?;
            }
        }
        Ok(())
    }

    fn draw(&self, spectra: &mut HashMap<usize, Spectrum>) -> Option<bool> {
        let mut watched = self.watched();
        if watched.listener.died() {
            return None;
        }
        let samples = watched.listener.latest();
        let draw = |bars: &usize| {
            let silent = vec![Bar::default(); *bars];
            let spectrum = spectra.entry(*bars).or_insert_with(Spectrum::new);
            (*bars, encoded(samples.as_ref().map_or(&silent, |samples| spectrum.bars(samples, *bars))))
        };
        let frames = watched.viewers.keys().map(draw).collect();
        self.frames.send_replace(Arc::new(frames));
        Some(!watched.viewers.is_empty())
    }

    fn rest(&self) -> bool {
        let mut watched = self.watched();
        if !watched.viewers.is_empty() && !watched.listener.died() {
            return false;
        }
        watched.listener.stop();
        watched.ticking = false;
        self.listening.send_replace(false);
        clock::info("visualizer stopped listening");
        true
    }

    async fn tick(self: Arc<Self>) {
        let (mut spectra, mut due, mut seen) = (HashMap::new(), Instant::now(), Instant::now());
        loop {
            let viewed = self.draw(&mut spectra);
            if viewed == Some(true) {
                seen = Instant::now();
            } else if (viewed.is_none() || seen.elapsed() > LINGER) && self.rest() {
                return;
            }
            due += Duration::from_secs(1) / FPS;
            sleep(due.saturating_duration_since(Instant::now())).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_two_characters_a_bar() {
        let mut spectrum = Spectrum::new();
        let silent = encoded(spectrum.bars(&[0; 2048], 5));
        assert_eq!(silent, "0000000000\n");
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
    }
}
