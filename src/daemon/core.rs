use crate::config;
use crate::fleet::Fleet;
use crate::mpris::Now;
use crate::own::OwnFile;
use crate::recognizer::Match;
use crate::state::State;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub key: String,
    pub artist: String,
    pub title: String,
    pub album: String,
}

#[derive(Default)]
pub struct Core {
    pub state: State,
    pub own: Option<(Track, OwnFile)>,
    pub resume_check: bool,
    player_key: String,
    paused_since: Option<f64>,
    silent_since: Option<f64>,
    reported_position: f64,
    await_report: bool,
    settle_until: f64,
    pending_resync: Option<(f64, f64)>,
}

impl Core {
    pub fn new(source: &str) -> Self {
        Self { state: State { source_pref: source.to_string(), ..State::default() }, ..Self::default() }
    }

    pub fn set_status(&mut self, status: &str, message: &str) {
        self.state.status = status.to_string();
        self.state.message = message.to_string();
    }

    pub fn clear_track(&mut self, status: &str, message: &str) {
        let old = std::mem::take(&mut self.state);
        self.state = State {
            anchor_wall: old.anchor_wall,
            source_pref: old.source_pref,
            source_label: old.source_label,
            vis_listening: old.vis_listening,
            idle_kind: old.idle_kind,
            idle_line1: old.idle_line1,
            idle_line2: old.idle_line2,
            idle_ok: old.idle_ok,
            idle_active: old.idle_active,
            ..State::default()
        };
        self.pending_resync = None;
        self.own = None;
        self.set_status(status, message);
    }

    pub fn forget_player(&mut self) {
        self.player_key.clear();
        self.await_report = false;
    }

    pub fn is_new(&self, now: &Now) -> bool {
        now.key() != self.player_key
    }

    pub fn begin(&mut self, now: &Now) {
        self.clear_track("playing", "");
        self.player_key = now.key();
        self.paused_since = None;
        self.reported_position = -1.0;
        self.state.idle_active = false;
        self.state.anchor_wall = 0.0;
        self.state.artist.clone_from(&now.artist);
        self.state.title.clone_from(&now.title);
        self.state.album.clone_from(&now.album);
        self.state.key = format!("mpris:{}", now.key());
        self.state.source_label = "player metadata (mpris)".to_string();
    }

    pub fn follow(&mut self, now: &Now, checkpointed: bool, wall: f64) {
        if now.duration > 0.0 {
            self.state.duration = now.duration;
        }
        self.state.player.clone_from(&now.player);
        let predicted = match self.state.playing {
            true => self.state.anchor_pos + wall - self.state.anchor_wall,
            false => self.state.anchor_pos,
        };
        let believed = self.believes(now, checkpointed, wall, predicted);
        self.state.anchor_pos = if believed { now.position } else { predicted };
        self.state.anchor_wall = wall;
        self.state.playing = now.playing();
        self.state.confidence = "player".to_string();
        self.state.status = if now.playing() { "playing" } else { "paused" }.to_string();
    }

    fn believes(&mut self, now: &Now, checkpointed: bool, wall: f64, predicted: f64) -> bool {
        let fresh = (now.position - self.reported_position).abs() > 0.001;
        self.reported_position = now.position;
        let away = (now.position - predicted).abs();
        if self.state.anchor_wall == 0.0 || self.state.playing != now.playing() {
            self.await_report = checkpointed;
        } else if fresh && self.await_report {
            self.await_report = false;
        } else if !(fresh && away > config::POSITION_RESYNC_TOLERANCE) {
            return fresh && !checkpointed && wall < self.settle_until && away > config::SETTLE_TOLERANCE;
        }
        if !checkpointed {
            self.settle_until = wall + config::SETTLE_SECONDS;
        }
        true
    }

    pub fn wants_quick_polls(&self, wall: f64) -> bool {
        self.state.playing && (self.await_report || wall < self.settle_until)
    }

    pub fn show_readout(&mut self, readout: Option<&Fleet>, take_over: bool) {
        let Some(fleet) = readout else { return };
        self.state.idle_kind = "fleet".to_string();
        (self.state.idle_line1, self.state.idle_line2) = fleet.summary();
        self.state.idle_ok = fleet.healthy();
        self.state.idle_active |= take_over;
    }

    pub fn rest(&mut self, readout: Option<&Fleet>, wall: f64) {
        self.show_readout(readout, false);
        if self.state.playing {
            self.paused_since = None;
            self.state.idle_active = false;
        } else if wall - *self.paused_since.get_or_insert(wall) >= config::PAUSE_IDLE_SECONDS {
            self.show_readout(readout, true);
        } else {
            self.state.idle_active = false;
        }
    }

    pub fn no_player(&mut self, readout: Option<&Fleet>) {
        if self.state.key.is_empty() {
            self.set_status("idle", "no player");
        } else {
            self.clear_track("idle", "no player");
            self.player_key.clear();
        }
        self.show_readout(readout, true);
    }

    pub fn anchor(&mut self, position: f64, wall: f64) {
        self.state.anchor_pos = position.max(0.0);
        self.state.anchor_wall = wall;
        self.state.playing = true;
        self.state.confidence = "anchored".to_string();
    }

    pub fn recognized(&mut self, found: &Match, end_wall: f64) {
        self.clear_track("playing", "");
        self.state.key.clone_from(&found.key);
        self.state.title.clone_from(&found.title);
        self.state.artist.clone_from(&found.artist);
        self.state.album.clone_from(&found.album);
        self.state.cover.clone_from(&found.cover);
        self.anchor(found.position_at_clip_end.unwrap_or(0.0), end_wall);
        if found.position_at_clip_end.is_none() {
            self.state.confidence = "estimated".to_string();
        }
    }

    pub fn recognized_again(&mut self, measured: Option<f64>, end_wall: f64) {
        self.state.status = "playing".to_string();
        let Some(measured) = measured else { return };
        let predicted = match self.state.playing {
            true => self.state.anchor_pos + end_wall - self.state.anchor_wall,
            false => self.state.anchor_pos,
        };
        // A repeated passage can match its other occurrence, so a jump needs a second measurement
        // that agrees with the first.
        let confirmed = self
            .pending_resync
            .is_some_and(|(position, wall)| (measured - (position + end_wall - wall)).abs() < config::RESYNC_TOLERANCE);
        if (measured - predicted).abs() <= config::RESYNC_TOLERANCE || confirmed {
            self.anchor(measured, end_wall);
            self.pending_resync = None;
        } else {
            self.pending_resync = Some((measured, end_wall));
            self.state.confidence = "estimated".to_string();
        }
    }

    pub fn silent(&mut self, readout: Option<&Fleet>, wall: f64) {
        if self.state.playing {
            self.state.anchor_pos = self.state.position_at(wall);
            self.state.anchor_wall = wall;
            self.state.playing = false;
            self.resume_check = true;
        }
        match self.state.key.is_empty() {
            true => self.set_status("idle", "silence"),
            false => self.set_status("paused", "paused / silent"),
        }
        let since = *self.silent_since.get_or_insert(wall);
        if self.state.key.is_empty() || wall - since >= config::PAUSE_IDLE_SECONDS {
            self.show_readout(readout, true);
        }
    }

    pub fn heard(&mut self, wall: f64) {
        self.silent_since = None;
        self.state.idle_active = false;
        let over = self.state.duration > 0.0 && self.state.position_at(wall) > self.state.duration + 5.0;
        if !self.state.key.is_empty() && over {
            self.clear_track("searching", "track ended");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(status: &str, position: f64) -> Now {
        Now {
            status: status.to_string(),
            artist: "A".to_string(),
            title: "T".to_string(),
            duration: 200.0,
            position,
            ..Now::default()
        }
    }

    fn playing(position: f64, wall: f64, checkpointed: bool) -> Core {
        let mut core = Core::new("mpris");
        core.begin(&now("Playing", position));
        core.follow(&now("Playing", position), checkpointed, wall);
        core
    }

    fn at(core: &Core, wall: f64) -> f64 {
        (core.state.position_at(wall) * 1000.0).round() / 1000.0
    }

    #[test]
    fn a_seek_is_followed_and_jitter_is_not() {
        let mut core = playing(10.0, 100.0, false);
        core.follow(&now("Playing", 20.5), false, 110.0);
        assert_eq!(at(&core, 110.0), 20.0);
        core.follow(&now("Playing", 80.0), false, 111.0);
        assert_eq!(at(&core, 111.0), 80.0);
    }

    #[test]
    fn a_stale_first_reading_settles() {
        let mut core = playing(10.0, 100.0, false);
        core.follow(&now("Playing", 10.4), false, 101.0);
        assert_eq!(at(&core, 101.0), 10.4);
        core.follow(&now("Playing", 15.0), false, 105.0);
        assert_eq!(at(&core, 105.0), 14.4);
    }

    #[test]
    fn a_checkpoint_waits_for_the_next_report() {
        let mut core = playing(10.0, 100.0, true);
        assert!(core.wants_quick_polls(100.0));
        core.follow(&now("Playing", 10.0), true, 105.0);
        assert_eq!(at(&core, 105.0), 15.0);
        core.follow(&now("Playing", 16.0), true, 106.0);
        assert_eq!((at(&core, 106.0), core.wants_quick_polls(106.0)), (16.0, false));
    }

    #[test]
    fn a_long_pause_hands_the_widget_over() {
        let fleet = Fleet::default();
        let mut core = playing(10.0, 100.0, false);
        core.follow(&now("Paused", 11.0), false, 101.0);
        core.rest(Some(&fleet), 101.0);
        assert!(!core.state.idle_active && core.state.idle_kind == "fleet");
        core.rest(Some(&fleet), 116.0);
        assert!(core.state.idle_active);
        core.follow(&now("Playing", 11.0), false, 117.0);
        core.rest(Some(&fleet), 117.0);
        assert!(!core.state.idle_active);
    }

    #[test]
    fn a_jump_needs_two_measurements() {
        let mut core = Core::new("loopback");
        core.recognized(&Match { key: "1".into(), position_at_clip_end: Some(30.0), ..Match::default() }, 100.0);
        core.recognized_again(Some(90.0), 115.0);
        assert_eq!((at(&core, 115.0), core.state.confidence.as_str()), (45.0, "estimated"));
        core.recognized_again(Some(105.5), 130.0);
        assert_eq!((at(&core, 130.0), core.state.confidence.as_str()), (105.5, "anchored"));
    }

    #[test]
    fn a_track_that_ran_out_is_dropped() {
        let mut core = Core::new("loopback");
        core.recognized(&Match { key: "1".into(), position_at_clip_end: Some(190.0), ..Match::default() }, 100.0);
        core.state.duration = 200.0;
        core.heard(114.0);
        assert_eq!(core.state.key, "1");
        core.heard(116.0);
        assert_eq!((core.state.key.as_str(), core.state.message.as_str()), ("", "track ended"));
    }
}
