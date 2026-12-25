use std::process::{Command, Stdio};
use std::time::Instant;

use super::keys::Key;
use super::view::SOURCES;
use super::{Link, Tui, View};
use crate::draft::Draft;
use crate::files::write_whole;
use crate::{config, editor};

const NOT_RUNNING: &str = "the daemon is not running";

impl Tui {
    pub fn control(&mut self, command: &[&str]) -> bool {
        let (state, link) = self.daemon();
        if link != Link::Up {
            self.say(NOT_RUNNING);
            return false;
        }
        if state.player.is_empty() {
            self.say("nothing local to control");
            return false;
        }
        let mut playerctl = Command::new("playerctl");
        playerctl.args(["--player", &state.player]).args(command);
        match playerctl.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(mut running) => {
                std::thread::spawn(move || running.wait());
                true
            }
            Err(_) => {
                self.say("playerctl is not installed");
                false
            }
        }
    }

    fn pick_source(&mut self, source: &str) {
        let (state, link) = self.daemon();
        if link != Link::Up || state.source_pref.is_empty() {
            return self.say(if link == Link::Up { "this daemon can't switch sources" } else { NOT_RUNNING });
        }
        if source == state.source_pref && self.requested.is_none() {
            return;
        }
        match write_whole(&config::source_file(), source) {
            Ok(()) => self.requested = Some((source.to_string(), Instant::now())),
            Err(error) => self.say(format!("couldn't save the source: {error}")),
        }
    }

    fn ask_edit(&mut self) {
        let (state, link) = self.daemon();
        if link != Link::Up {
            return self.say(NOT_RUNNING);
        }
        match editor::target(&state) {
            Ok(_) => self.editing = true,
            Err(problem) => self.say(problem),
        }
    }

    fn start_sync(&mut self) {
        let (state, link) = self.daemon();
        if link != Link::Up {
            return self.say(NOT_RUNNING);
        }
        match Draft::start(&state, state.position()) {
            Ok(draft) => {
                self.draft = Some(draft);
                (self.help, self.seeking, self.confirm) = (false, None, None);
                self.say("tap enter as each line starts");
            }
            Err(problem) => self.say(problem),
        }
    }

    fn toggle_original(&mut self) {
        let (state, link) = self.daemon();
        if self.has_scripts(&state, self.view(&state, link)) {
            self.original = !self.original;
        } else {
            self.say("no original script for this track");
        }
    }

    fn scroll(&mut self, key: Key) {
        let (state, link) = self.daemon();
        if !matches!(self.view(&state, link), View::Synced | View::Plain) {
            return;
        }
        let (from, page) = (self.scroll.unwrap_or(self.top), self.room.saturating_sub(2).max(1));
        self.scroll_to(match key {
            Key::Up | Key::Letter('k') => from.saturating_sub(1),
            Key::Down | Key::Letter('j') => from.saturating_add(1),
            Key::PageUp => from.saturating_sub(page),
            Key::PageDown => from.saturating_add(page),
            Key::Home | Key::Letter('g') => 0,
            _ => usize::MAX,
        });
    }

    pub fn press(&mut self, key: Key) {
        if key == Key::Letter('?') || key == Key::Escape && self.help {
            self.help = !self.help;
            return;
        }
        if self.draft.is_some() && self.press_syncing(key) {
            return;
        }
        match key {
            Key::Letter('q' | 'Q') => self.quit = true,
            Key::Letter(' ') => drop(self.control(&["play-pause"])),
            Key::Letter('n') => drop(self.control(&["next"])),
            Key::Letter('p') => drop(self.control(&["previous"])),
            Key::Letter('h') => self.pinned = !self.pinned,
            Key::Letter('v') => self.visualizer = !self.visualizer,
            Key::Letter('o') => self.toggle_original(),
            Key::Letter('e') => self.ask_edit(),
            Key::Letter('s') => self.start_sync(),
            Key::Letter(number @ '1'..='4') => self.pick_source(SOURCES[number as usize - '1' as usize].0),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End => self.scroll(key),
            Key::Letter('j' | 'k' | 'g' | 'G') => self.scroll(key),
            _ => {}
        }
    }
}
