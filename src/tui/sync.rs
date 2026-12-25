use std::time::Instant;

use super::keys::Key;
use super::row::{Row, Style};
use super::sheet::{LEAD_IN, centred_on, sung};
use super::view::{QUIET, SHEET, TITLE};
use super::{FLASH, Link, Tui};
use crate::draft::Draft;
use crate::state::State;
use crate::text::plural;

const GUTTER: usize = 11;
// Past the daemon's resync tolerance, so the seek is believed on its next poll.
const SEEK_STEP: f64 = 5.0;
const SHIFT_STEP: f64 = 0.1;
const SEEK_TOLERANCE: f64 = 0.3;
const SEEK_SECONDS: f64 = 3.0;
const ELSEWHERE: &str = "that track isn't playing";

fn stamp(start: Option<f64>) -> String {
    let Some(start) = start else { return "·".to_string() };
    let hundredths = (start * 100.0).round_ties_even() as u64;
    format!("{}:{:02}.{:02}", hundredths / 6000, hundredths / 100 % 60, hundredths % 100)
}

impl Tui {
    fn draft_rows(&self, draft: &Draft, position: f64, width: usize, height: usize) -> Vec<Row> {
        let lines = if self.original { &draft.texts } else { &draft.shown };
        let mut wrapped = Vec::new();
        let mut starts = Vec::new();
        for (index, words) in lines.iter().enumerate() {
            starts.push(wrapped.len());
            let row = Row::new(sung(words), Style::default());
            wrapped.extend(row.wrapped(width.saturating_sub(GUTTER).max(1)).into_iter().map(|row| (index, row)));
        }
        starts.push(wrapped.len());
        let mark = draft.cursor.min(lines.len() - 1);
        let last = wrapped.len().saturating_sub(height) as isize;
        let top = centred_on(starts[mark], starts[mark + 1], height).min(last).max(0) as usize;
        let marked = Style::ink(self.accent).bold();
        let sung_now = draft.current(position + LEAD_IN);
        let shown = wrapped.into_iter().enumerate().skip(top).take(height).map(|(row, (index, words))| {
            let (style, beside) = match index {
                _ if index == draft.cursor => (marked, marked),
                _ if sung_now == Some(index) => (TITLE, QUIET),
                _ if draft.times[index].is_some() => (SHEET, QUIET),
                _ => (QUIET, QUIET),
            };
            let pointer = if index == draft.cursor { "▸ " } else { "  " };
            let gutter = match row == starts[index] {
                true => format!("{pointer}{:>7}  ", stamp(draft.times[index])),
                false => " ".repeat(GUTTER),
            };
            Row::new(&gutter, beside).joined(&words.styled(style))
        });
        shown.collect()
    }

    pub fn syncing(&mut self, state: &State, position: f64, width: usize, height: usize) -> Vec<Row> {
        self.room = height;
        match &self.draft {
            Some(draft) if draft.key == state.key => self.draft_rows(draft, position, width, height),
            draft => {
                let title = draft.as_ref().map_or("", |draft| draft.title.as_str());
                let what = "It isn't playing now. Play it again to carry on, or esc to leave.";
                self.message(&format!("Syncing {title}"), what, width, height)
            }
        }
    }

    pub fn sync_keys(&self) -> Vec<Row> {
        let caps = |keys: &[(&str, &str)]| {
            let caps: Vec<Row> = keys.iter().map(|(key, label)| self.cap(key, label, Style::default())).collect();
            Row::join(&caps, "   ")
        };
        let left = self.draft.as_ref().map_or(0, Draft::left);
        let note = match left {
            0 => "Every line tapped: w saves them.".to_string(),
            _ => format!("{left} line{} to tap", plural(left)),
        };
        vec![
            caps(&[("enter", "tap"), ("backspace", "undo"), ("↑↓", "line"), ("←→", "5 s"), ("0", "from the top")]),
            caps(&[("-", "earlier"), ("+", "later"), ("w", "save"), ("esc", "leave")]),
            Row::new(&note, QUIET),
        ]
    }

    pub fn press_syncing(&mut self, key: Key) -> bool {
        let page = (self.room / 2).max(1) as isize;
        let Some(draft) = &mut self.draft else { return false };
        match key {
            Key::Enter => self.tap(),
            Key::Backspace => draft.untap(),
            Key::Up | Key::Letter('k') => draft.step(-1),
            Key::Down | Key::Letter('j') => draft.step(1),
            Key::PageUp => draft.step(-page),
            Key::PageDown => draft.step(page),
            Key::Home | Key::Letter('g') => draft.step(isize::MIN),
            Key::End | Key::Letter('G') => draft.step(isize::MAX),
            Key::Left => self.seek(-SEEK_STEP),
            Key::Right => self.seek(SEEK_STEP),
            Key::Letter('0') => self.seek(f64::NEG_INFINITY),
            Key::Letter('-' | '_') => self.shift(-SHIFT_STEP),
            Key::Letter('+' | '=') => self.shift(SHIFT_STEP),
            Key::Letter('w') => self.save_sync(),
            Key::Escape => self.leave_sync(key, "esc"),
            Key::Letter('s') => self.leave_sync(key, "s"),
            Key::Letter('q' | 'Q') => {
                let changed = draft.changed;
                self.quit = !changed || self.twice(Key::Letter('q'), "not saved: w saves it, q again quits");
            }
            Key::Letter('e') => self.say("save the sync or leave it first"),
            _ => return false,
        }
        true
    }

    fn leave_sync(&mut self, key: Key, name: &str) {
        let changed = self.draft.as_ref().is_some_and(|draft| draft.changed);
        if !changed || self.twice(key, &format!("not saved: w saves it, {name} again drops it")) {
            self.draft = None;
        }
    }

    fn save_sync(&mut self) {
        match self.draft.as_mut().map(Draft::save) {
            Some(Ok(said)) => {
                self.draft = None;
                self.say(said);
            }
            Some(Err(problem)) => self.say(problem),
            None => {}
        }
    }

    fn shift(&mut self, seconds: f64) {
        let Some(draft) = &mut self.draft else { return };
        draft.shift(seconds);
        let moved = draft.shifted;
        self.say(match moved {
            0.0 => "every line back where it was".to_string(),
            _ => format!("every line {:.1} s {}", moved.abs(), if moved > 0.0 { "later" } else { "earlier" }),
        });
    }

    fn twice(&mut self, key: Key, warning: &str) -> bool {
        let again = self.confirm.take().is_some_and(|(pending, until)| pending == key && Instant::now() < until);
        if !again {
            self.confirm = Some((key, Instant::now() + FLASH));
            self.say(warning);
        }
        again
    }

    fn tap(&mut self) {
        let (state, link) = self.daemon();
        if link != Link::Up || self.draft.as_ref().is_none_or(|draft| draft.key != state.key) {
            return self.say(ELSEWHERE);
        }
        if self.landing(&state).is_some() {
            return self.say("waiting for the player to get there");
        }
        let clash = self.draft.as_mut().map_or(0, |draft| draft.tap(state.position()));
        if clash > 0 {
            self.say(format!("{clash} line{} out of order with that: tap again, or backspace", plural(clash)));
        }
    }

    fn seek(&mut self, step: f64) {
        let (state, _) = self.daemon();
        if self.draft.as_ref().is_none_or(|draft| draft.key != state.key) {
            return self.say(ELSEWHERE);
        }
        let position = self.landing(&state).unwrap_or_else(|| state.position());
        let end = if state.duration > 0.0 { state.duration } else { f64::INFINITY };
        let target = (position + step).max(0.0).min(end);
        if target == position {
            return;
        }
        // By an amount, because VLC ignores a seek to a position.
        let by = format!("{:.3}{}", (target - position).abs(), if target > position { "+" } else { "-" });
        if self.control(&["position", &by]) {
            self.seeking = Some((target, Instant::now()));
        }
    }

    fn landing(&mut self, state: &State) -> Option<f64> {
        let (target, since) = self.seeking?;
        let elapsed = since.elapsed().as_secs_f64();
        let expected = target + if state.playing { elapsed } else { 0.0 };
        if (state.position() - expected).abs() < SEEK_TOLERANCE || elapsed > SEEK_SECONDS {
            self.seeking = None;
        }
        self.seeking.map(|_| expected)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{Heard, held};
    use super::*;

    fn syncing(position: f64) -> Tui {
        let state = State {
            title: "T".into(),
            key: "k".into(),
            lyrics_file: "/x/T.lrc".into(),
            lyrics: vec![(1.0, "a".into()), (2.0, "b".into()), (3.0, "c".into())],
            anchor_pos: position,
            ..State::default()
        };
        let mut tui = Tui::new();
        *held(&tui.heard) = Heard { state: Arc::new(state), alive: Some(true), at: Instant::now() };
        tui.press(Key::Letter('s'));
        tui
    }

    #[test]
    fn taps_time_the_marked_line() {
        let mut tui = syncing(1.5);
        tui.press(Key::Enter);
        let draft = tui.draft.as_ref().unwrap();
        assert_eq!((draft.times[1], draft.cursor, draft.changed), (Some(1.5), 2, true));
        tui.press(Key::Backspace);
        assert_eq!(tui.draft.as_ref().unwrap().times[1], Some(2.0));
    }

    #[test]
    fn unsaved_taps_are_dropped_only_when_asked_twice() {
        let mut tui = syncing(1.5);
        tui.press(Key::Enter);
        tui.press(Key::Escape);
        assert!(tui.draft.is_some());
        tui.press(Key::Letter('q'));
        assert!(!tui.quit);
        tui.press(Key::Letter('q'));
        assert!(tui.quit);
        let mut tui = syncing(1.5);
        tui.press(Key::Escape);
        assert!(tui.draft.is_none());
    }

    #[test]
    fn stamps_are_exact_to_the_hundredth() {
        assert_eq!([Some(62.345), Some(0.0), None].map(stamp), ["1:02.34", "0:00.00", "·"]);
    }

    #[test]
    fn the_marker_stands_beside_its_line() {
        let mut tui = syncing(1.5);
        let (state, _) = tui.daemon();
        let rows = tui.syncing(&state, 1.5, 30, 10);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].width(), GUTTER + 1);
    }
}
