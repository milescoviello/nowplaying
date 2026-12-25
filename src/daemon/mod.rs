mod core;
mod covers;
mod load;
mod ticks;

use std::io;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Notify, watch};
use tokio::task::{AbortHandle, spawn_blocking};
use tokio::time::{Instant, sleep, timeout};

use crate::fleet::{self, Fleet};
use crate::state::State;
use crate::visualizer::Feed;
use crate::{clock, config, mpris};
use core::Core;
use ticks::Ticks;

const HEARTBEAT: Duration = Duration::from_secs(5);
const BURST: Duration = Duration::from_millis(150);

struct Readout {
    settings: fleet::Settings,
    polling: AtomicBool,
    latest: Mutex<Option<(Instant, Fleet)>>,
}

pub struct Daemon {
    core: Mutex<Core>,
    published: watch::Sender<Arc<str>>,
    player_changed: Notify,
    feed: Arc<Feed>,
    readout: Arc<Readout>,
    loading: Mutex<Option<AbortHandle>>,
    reloading: Mutex<Option<AbortHandle>>,
}

#[derive(Serialize)]
struct StateFile<'s> {
    #[serde(flatten)]
    state: &'s State,
    written_at: f64,
    position: f64,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn replace(slot: &Mutex<Option<AbortHandle>>, task: Option<AbortHandle>) {
    if let Some(old) = std::mem::replace(&mut *held(slot), task) {
        old.abort();
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    spawn_blocking(work).await.map_err(|error| error.to_string())
}

fn write_state(state: &State) -> io::Result<()> {
    let position = (state.position() * 1000.0).round() / 1000.0;
    let text = serde_json::to_string(&StateFile { state, written_at: clock::wall(), position })?;
    let partial = config::state_file().with_extension("tmp");
    std::fs::write(&partial, text)?;
    std::fs::rename(partial, config::state_file())
}

impl Readout {
    fn latest(self: &Arc<Self>) -> Option<Fleet> {
        let latest = held(&self.latest).clone();
        let fresh = latest.as_ref().is_some_and(|(at, _)| at.elapsed().as_secs_f64() < self.settings.poll_seconds);
        if !fresh && !self.polling.swap(true, Ordering::Relaxed) {
            let readout = Arc::clone(self);
            spawn_blocking(move || {
                let fleet = fleet::poll(&readout.settings);
                *held(&readout.latest) = Some((Instant::now(), fleet));
                readout.polling.store(false, Ordering::Relaxed);
            });
        }
        latest.map(|(_, fleet)| fleet)
    }
}

impl Daemon {
    fn new(source: &str) -> Arc<Self> {
        Arc::new(Self {
            core: Mutex::new(Core::new(source)),
            published: watch::Sender::new(Arc::from("")),
            player_changed: Notify::new(),
            feed: Feed::new(),
            readout: Arc::new(Readout {
                settings: fleet::Settings::load(),
                polling: AtomicBool::new(false),
                latest: Mutex::default(),
            }),
            loading: Mutex::default(),
            reloading: Mutex::default(),
        })
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        held(&self.core)
    }

    fn key(&self) -> String {
        self.core().state.key.clone()
    }

    fn line(&self) -> Arc<str> {
        let state = serde_json::to_string(&self.core().state).unwrap_or_default();
        Arc::from(state + "\n")
    }

    fn broadcast(&self) {
        if let Err(error) = write_state(&self.core().state) {
            clock::debug(format!("state file: {error}"));
        }
        if self.published.receiver_count() > 0 {
            self.published.send_replace(self.line());
        }
    }

    fn cancel_loads(&self) {
        replace(&self.loading, None);
        replace(&self.reloading, None);
    }

    async fn nap(&self, seconds: Duration) {
        if timeout(seconds, self.player_changed.notified()).await.is_ok() {
            // Players publish a change in a burst: title, then artist, then artwork.
            sleep(BURST).await;
        }
    }

    async fn serve_client(self: Arc<Self>, stream: UnixStream) {
        let (mut from, mut to) = stream.into_split();
        let mut published = self.published.subscribe();
        let mut line = self.line();
        let mut ignored = [0; 64];
        loop {
            if to.write_all(line.as_bytes()).await.is_err() {
                return;
            }
            loop {
                tokio::select! {
                    changed = published.changed() => match changed {
                        Ok(()) => break,
                        Err(_) => return,
                    },
                    read = from.read(&mut ignored) => if !matches!(read, Ok(1..)) { return },
                }
            }
            line = Arc::clone(&published.borrow_and_update());
        }
    }

    async fn accept(self: Arc<Self>, listener: UnixListener) {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(Arc::clone(&self).serve_client(stream));
        }
    }

    async fn beat(self: Arc<Self>) {
        loop {
            sleep(HEARTBEAT).await;
            self.broadcast();
        }
    }

    async fn note_visualizer(self: Arc<Self>) {
        let mut listening = self.feed.listening();
        while listening.changed().await.is_ok() {
            self.core().state.vis_listening = *listening.borrow_and_update();
            self.broadcast();
        }
    }

    async fn watch_players(self: Arc<Self>) {
        loop {
            let mut follow = Command::new("playerctl");
            follow.args(mpris::FOLLOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
            let mut follow = match follow.kill_on_drop(true).spawn() {
                Ok(follow) => follow,
                Err(error) => return clock::debug(format!("not following players: {error}")),
            };
            let mut lines = follow.stdout.take().map(|output| BufReader::new(output).split(b'\n'));
            while let Some(Ok(Some(_))) = match &mut lines {
                Some(lines) => Some(lines.next_segment().await),
                None => None,
            } {
                self.player_changed.notify_one();
            }
            let _ = follow.kill().await;
            sleep(Duration::from_secs(5)).await;
        }
    }

    async fn serve_visualizer(self: Arc<Self>) {
        if let Err(error) = Arc::clone(&self.feed).serve().await {
            clock::warning(format!("visualizer unavailable: {error}"));
        }
    }
}

fn listen() -> io::Result<UnixListener> {
    let path = config::socket_path();
    std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::write(config::pid_path(), std::process::id().to_string())?;
    clock::info(format!("listening on {}", path.display()));
    Ok(listener)
}

fn stop_listening() {
    let ours = std::fs::read_to_string(config::pid_path()).is_ok_and(|pid| pid == std::process::id().to_string());
    if ours {
        let _ = std::fs::remove_file(config::socket_path());
        let _ = std::fs::remove_file(config::pid_path());
    }
}

async fn serve(source: String) -> io::Result<()> {
    let (mut terminated, mut interrupted) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    let listener = listen()?;
    let _ = blocking(covers::prune).await;
    let daemon = Daemon::new(&source);
    daemon.core().set_status("idle", "starting up");
    tokio::spawn(Arc::clone(&daemon).accept(listener));
    tokio::spawn(Arc::clone(&daemon).beat());
    tokio::spawn(Arc::clone(&daemon).watch_players());
    tokio::spawn(Arc::clone(&daemon).note_visualizer());
    tokio::spawn(Arc::clone(&daemon).serve_visualizer());
    tokio::select! {
        () = Ticks::new(Arc::clone(&daemon)).run() => {}
        _ = terminated.recv() => {}
        _ = interrupted.recv() => {}
    }
    daemon.feed.close();
    stop_listening();
    Ok(())
}

pub fn run(source: &str, verbose: bool) -> Result<(), String> {
    for folder in [config::cache_dir(), config::lyrics_cache_dir(), config::covers_dir()] {
        std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    clock::open_log(verbose);
    // Autostart passes the same --source at every login, which would undo a choice made in the popup.
    let saved = ticks::saved_source();
    if let Some(saved) = saved.as_ref().filter(|saved| *saved != source) {
        clock::info(format!("using the saved source {saved} over --source {source}"));
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let runtime = runtime.map_err(|error| error.to_string())?;
    let served = runtime.block_on(serve(saved.unwrap_or_else(|| source.to_string())));
    runtime.shutdown_background();
    served.map_err(|error| error.to_string())
}
