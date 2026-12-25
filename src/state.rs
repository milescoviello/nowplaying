use serde::{Deserialize, Serialize};

use crate::clock;

pub type Line = (f64, String);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: String,
    pub cover_file: String,
    pub key: String,
    pub playing: bool,
    pub anchor_wall: f64,
    pub anchor_pos: f64,
    pub duration: f64,
    pub player: String,
    pub lyrics: Vec<Line>,
    pub lyrics_original: Vec<Line>,
    pub lyrics_synced: bool,
    pub lyrics_plain: String,
    pub lyrics_plain_original: String,
    pub lyrics_source: String,
    pub lyrics_file: String,
    pub source_pref: String,
    pub source_label: String,
    pub vis_listening: bool,
    pub message: String,
    pub confidence: String,
    pub idle_kind: String,
    pub idle_line1: String,
    pub idle_line2: String,
    pub idle_ok: bool,
    pub idle_active: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            status: "starting".to_string(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            cover: String::new(),
            cover_file: String::new(),
            key: String::new(),
            playing: false,
            anchor_wall: 0.0,
            anchor_pos: 0.0,
            duration: 0.0,
            player: String::new(),
            lyrics: Vec::new(),
            lyrics_original: Vec::new(),
            lyrics_synced: false,
            lyrics_plain: String::new(),
            lyrics_plain_original: String::new(),
            lyrics_source: String::new(),
            lyrics_file: String::new(),
            source_pref: String::new(),
            source_label: String::new(),
            vis_listening: false,
            message: String::new(),
            confidence: String::new(),
            idle_kind: String::new(),
            idle_line1: String::new(),
            idle_line2: String::new(),
            idle_ok: true,
            idle_active: false,
        }
    }
}

impl State {
    pub fn position_at(&self, wall: f64) -> f64 {
        if self.playing { (self.anchor_pos + wall - self.anchor_wall).max(0.0) } else { self.anchor_pos }
    }

    pub fn position(&self) -> f64 {
        self.position_at(clock::wall())
    }

    pub fn has_original(&self) -> bool {
        !self.lyrics_original.is_empty() && self.lyrics_original.len() == self.lyrics.len()
    }

    pub fn written_lines(&self) -> &[Line] {
        if self.has_original() { &self.lyrics_original } else { &self.lyrics }
    }

    pub fn written_plain(&self) -> &str {
        if self.lyrics_plain_original.is_empty() { &self.lyrics_plain } else { &self.lyrics_plain_original }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_runs_only_while_playing() {
        let mut state = State { anchor_pos: 10.0, anchor_wall: 100.0, ..State::default() };
        assert_eq!(state.position_at(105.0), 10.0);
        state.playing = true;
        assert_eq!(state.position_at(105.0), 15.0);
        assert_eq!(state.position_at(0.0), 0.0);
    }

    #[test]
    fn an_older_or_newer_daemon_can_be_read() {
        let state: State = serde_json::from_str(r#"{"title": "A", "lyrics": [[1, "x"]], "later": 1}"#).unwrap();
        assert_eq!((state.title.as_str(), state.idle_ok), ("A", true));
        assert_eq!(state.lyrics, [(1.0, "x".to_string())]);
    }
}
