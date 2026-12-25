use std::sync::Arc;
use std::time::Duration;

use tokio::time::{Instant, sleep, timeout};

use super::core::Track;
use super::{Daemon, blocking};
use crate::audio::{self, Recording, loudness};
use crate::enrich::{self, Info};
use crate::files::{Changed, changed};
use crate::mpris::{self, Now};
use crate::recognizer::{self, Match};
use crate::{clock, config};

struct Listening {
    source: String,
    recording: Recording,
}

pub struct Ticks {
    daemon: Arc<Daemon>,
    listening: Option<Listening>,
    saved: Option<Changed>,
    recognized_at: Option<Instant>,
}

struct Player {
    now: Now,
    checkpointed: bool,
}

pub fn saved_source() -> Option<String> {
    let path = config::source_file();
    let source = std::fs::read_to_string(&path).ok()?.trim().to_string();
    if !config::SOURCES.contains(&source.as_str()) {
        clock::warning(format!("ignoring unknown source {source:?} in {}", path.display()));
        return None;
    }
    Some(source)
}

fn from_session(info: Info) -> Now {
    Now {
        status: if info.playing() { "Playing" } else { "Paused" }.to_string(),
        artist: info.artist,
        title: info.title,
        album: info.album,
        duration: info.duration,
        position: info.position,
        art_url: info.art_url,
        player: String::new(),
    }
}

async fn player() -> Option<Player> {
    let here = blocking(mpris::poll).await.ok().flatten().filter(|now| now.usable() && !now.stopped());
    if here.as_ref().is_some_and(Now::playing) {
        return here.map(|now| Player { now, checkpointed: false });
    }
    // A Plex client on another device publishes nothing here, but the server knows what it plays.
    let session = blocking(enrich::from_plex).await.ok().flatten();
    let session = session.filter(|info| info.usable() && !info.state.is_empty() && !info.title.is_empty());
    match session.filter(|info| here.is_none() || info.playing()) {
        Some(info) => Some(Player { now: from_session(info), checkpointed: true }),
        None => here.map(|now| Player { now, checkpointed: false }),
    }
}

impl Ticks {
    pub fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon, listening: None, saved: changed(&config::source_file()), recognized_at: None }
    }

    pub async fn run(mut self) {
        loop {
            self.tick().await;
            self.daemon.broadcast();
        }
    }

    fn check_saved_source(&mut self) {
        let now = changed(&config::source_file());
        if now != self.saved {
            self.saved = now;
            if let Some(source) = saved_source() {
                self.switch(&source);
            }
        }
    }

    fn switch(&mut self, source: &str) {
        let mut core = self.daemon.core();
        if core.state.source_pref == source {
            return;
        }
        clock::info(format!("source: {} -> {source}", core.state.source_pref));
        core.state.source_pref = source.to_string();
        if matches!(source, "loopback" | "mic") && core.state.key.starts_with("mpris:") {
            core.forget_player();
            core.state.idle_active = false;
            core.clear_track("searching", "listening");
            self.daemon.cancel_loads();
        }
        drop(core);
        if source == "mpris" {
            self.stop_listening();
        }
    }

    fn stop_listening(&mut self) {
        if self.listening.take().is_some() {
            clock::info("closing capture stream");
        }
    }

    async fn tick(&mut self) {
        self.check_saved_source();
        self.daemon.check_own_lyrics();
        let source = self.daemon.core().state.source_pref.clone();
        if source == "mpris" || source == "auto" {
            let _ = timeout(Duration::ZERO, self.daemon.player_changed.notified()).await;
            if let Some(player) = player().await {
                self.stop_listening();
                return self.follow(player).await;
            }
            if source == "mpris" {
                self.stop_listening();
                self.daemon.cancel_loads();
                let readout = self.daemon.readout.latest();
                self.daemon.core().no_player(readout.as_ref());
                self.daemon.broadcast();
                return self.daemon.nap(Duration::from_secs(2)).await;
            }
            let mut core = self.daemon.core();
            core.forget_player();
            core.state.player.clear();
        }
        self.listen(&source).await;
    }

    async fn follow(&mut self, player: Player) {
        let Player { now, checkpointed } = player;
        let readout = self.daemon.readout.latest();
        let quick = {
            let mut core = self.daemon.core();
            let new = core.is_new(&now);
            if new {
                core.begin(&now);
            }
            let wall = clock::wall();
            core.follow(&now, checkpointed, wall);
            core.rest(readout.as_ref(), wall);
            let quick = core.wants_quick_polls(wall);
            drop(core);
            if new {
                self.daemon.start_loading(&now);
            }
            quick
        };
        self.daemon.broadcast();
        self.daemon.nap(Duration::from_millis(if quick { 250 } else { 1000 })).await;
    }

    async fn open(&mut self, preference: &str) -> bool {
        let preference = preference.to_string();
        let (source, reason) = blocking(move || audio::resolve(&preference)).await.unwrap_or((None, ""));
        let Some(source) = source else {
            self.daemon.core().set_status("error", "no audio source available");
            return false;
        };
        self.daemon.core().state.source_label = reason.to_string();
        let open = self.listening.as_mut().is_some_and(|open| open.source == source && open.recording.alive());
        if !open {
            self.listening = None;
            match Recording::start(&source) {
                Ok(recording) => {
                    clock::info(format!("capture stream open on {source} ({reason})"));
                    self.listening = Some(Listening { source, recording });
                }
                Err(_) => {
                    self.daemon.core().set_status("error", "could not open the audio device");
                    return false;
                }
            }
        }
        true
    }

    async fn listen(&mut self, preference: &str) {
        if !self.open(preference).await {
            return sleep(config::IDLE_POLL).await;
        }
        let Some(listening) = &self.listening else { return };
        let Some(probe) = listening.recording.last(config::PROBE_SECONDS) else {
            return sleep(Duration::from_millis(500)).await;
        };
        if loudness(&probe.samples) < config::SILENCE_RMS {
            let readout = self.daemon.readout.latest();
            self.daemon.core().silent(readout.as_ref(), clock::wall());
            self.daemon.broadcast();
            return sleep(config::IDLE_POLL).await;
        }
        self.daemon.core().heard(clock::wall());
        if self.daemon.key().is_empty() {
            self.daemon.core().set_status("searching", "listening for a match");
            self.daemon.broadcast();
            self.recognize().await;
            if self.daemon.key().is_empty() {
                sleep(config::SEARCH_INTERVAL).await;
            }
            return;
        }
        let due = self.recognized_at.is_none_or(|at| at.elapsed() >= config::VERIFY_INTERVAL);
        if std::mem::take(&mut self.daemon.core().resume_check) || due {
            return self.recognize().await;
        }
        {
            let state = &mut self.daemon.core().state;
            state.playing = true;
            state.status = "playing".to_string();
        }
        sleep(config::IDLE_POLL).await;
    }

    async fn recognize(&mut self) {
        let clip = self.listening.as_ref().and_then(|listening| listening.recording.last(config::CLIP_SECONDS));
        let Some(clip) = clip else { return sleep(Duration::from_millis(500)).await };
        if loudness(&clip.samples) < config::SILENCE_RMS {
            let readout = self.daemon.readout.latest();
            return self.daemon.core().silent(readout.as_ref(), clock::wall());
        }
        self.recognized_at = Some(Instant::now());
        let end_wall = clip.end_wall;
        let answer = blocking(move || recognizer::recognize(&clip).map_err(|error| error.to_string())).await;
        match answer.and_then(|answer| answer) {
            Err(error) => {
                clock::warning(format!("recognition failed: {error}"));
                self.daemon.core().state.message = format!("lookup failed: {error}");
            }
            Ok(None) if self.daemon.key().is_empty() => self.daemon.core().set_status("searching", "no match yet"),
            Ok(None) => clock::debug("no match while locked; keeping the track"),
            Ok(Some(found)) if found.key == self.daemon.key() => {
                self.daemon.core().recognized_again(found.position_at_clip_end, end_wall);
            }
            Ok(Some(found)) => self.new_track(found, end_wall).await,
        }
    }

    async fn new_track(&self, found: Match, end_wall: f64) {
        clock::info(format!("new track: {} - {}", found.artist, found.title));
        self.daemon.cancel_loads();
        self.daemon.core().recognized(&found, end_wall);
        if !found.cover.is_empty() {
            self.daemon.load_cover(&found.cover).await;
        }
        self.daemon.broadcast();
        let Match { key, title, artist, album, .. } = found;
        self.daemon.load_lyrics(Track { key, artist, title, album }).await;
    }
}
