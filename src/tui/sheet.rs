use std::time::{Duration, Instant};

use super::row::{Row, Style, centred_lines};
use super::view::{SHEET, TITLE};
use super::{Tui, View};
use crate::lyrics::current;
use crate::state::{Line, State};
use crate::text;

// The panel widget's default, so both change line together.
pub const LEAD_IN: f64 = 0.3;
const FOLLOW_AT: f64 = 0.4;
const RESUME: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct Wrapped {
    made: (Vec<Line>, bool, usize),
    rows: Vec<Row>,
    starts: Vec<usize>,
}

fn fade(middle: f64, height: usize) -> Style {
    let (height, focus) = (height as f64, height as f64 * FOLLOW_AT);
    let near = match middle < focus {
        true => middle / focus.max(1.0),
        false => (height - 1.0 - middle) / (height - 1.0 - focus).max(1.0),
    };
    let level = (255.0 * (0.16 + 0.6 * near.clamp(0.0, 1.0).sqrt())).round_ties_even() as u8;
    Style::ink([level; 3])
}

pub fn centred_on(start: usize, end: usize, height: usize) -> isize {
    ((start + end) as f64 / 2.0 - height as f64 * FOLLOW_AT).round_ties_even() as isize
}

pub fn sung(words: &str) -> &str {
    if words.is_empty() { "♪" } else { words }
}

impl Tui {
    fn settle(&mut self, total: usize, top: isize, height: usize) -> usize {
        let top = top.clamp(0, total.saturating_sub(height) as isize) as usize;
        self.scroll = self.scroll.map(|_| top);
        (self.top, self.room) = (top, height);
        top
    }

    fn wrap(&mut self, state: &State, width: usize) {
        let original = self.original && state.has_original();
        let lines = if original { &state.lyrics_original } else { &state.lyrics };
        if (&self.wrapped.made.0, self.wrapped.made.1, self.wrapped.made.2) == (lines, original, width) {
            return;
        }
        let words: Vec<Row> = lines.iter().map(|(_, words)| Row::new(sung(words), Style::default())).collect();
        let (rows, starts) = centred_lines(&words, width);
        let end = rows.len() + 1;
        self.wrapped = Wrapped {
            made: (lines.clone(), original, width),
            rows: std::iter::once(Row::default()).chain(rows).chain([Row::default()]).collect(),
            starts: starts.into_iter().map(|start| start + 1).chain([end]).collect(),
        };
    }

    pub fn synced(&mut self, state: &State, position: f64, width: usize, height: usize) -> Vec<Row> {
        let now = current(&state.lyrics, position + LEAD_IN);
        self.wrap(state, width);
        if self.scrolled_at.elapsed() > RESUME {
            self.scroll = None;
        }
        let starts = self.wrapped.starts.clone();
        let followed = now.map_or(0, |line| centred_on(starts[line], starts[line + 1], height));
        let top = self.scroll.map_or(followed, |top| top.min(self.wrapped.rows.len()) as isize);
        let top = self.settle(self.wrapped.rows.len(), top, height);
        let mut out = vec![Row::default(); height.min(self.wrapped.rows.len())];
        for (index, bounds) in starts.windows(2).enumerate() {
            let (first, last) = (bounds[0].max(top), bounds[1].min(top + height));
            let middle = (bounds[0] + bounds[1] - 1) as f64 / 2.0 - top as f64;
            let style = if now == Some(index) { TITLE } else { fade(middle, height) };
            for row in first..last {
                out[row - top] = self.wrapped.rows[row].clone().styled(style);
            }
        }
        out
    }

    pub fn plain(&mut self, state: &State, width: usize, height: usize) -> Vec<Row> {
        let lines: Vec<Row> = text::lines(&state.lyrics_plain).into_iter().map(|line| Row::new(line, SHEET)).collect();
        let (lines, _) = centred_lines(&lines, width);
        let rows: Vec<Row> = std::iter::once(Row::default()).chain(lines).chain([Row::default()]).collect();
        let top = self.scroll.unwrap_or(0).min(rows.len()) as isize;
        let top = self.settle(rows.len(), top, height);
        rows.into_iter().skip(top).take(height).collect()
    }

    pub fn has_scripts(&self, state: &State, view: View) -> bool {
        match (view, &self.draft) {
            (View::Sync, Some(draft)) => draft.texts != draft.shown,
            (View::Synced, _) => state.has_original(),
            _ => false,
        }
    }

    pub fn scroll_to(&mut self, top: usize) {
        self.scroll = Some(top);
        self.scrolled_at = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lyrics(count: usize) -> State {
        let lyrics = (0..count).map(|line| (line as f64, format!("line {line}"))).collect();
        State { title: "T".into(), lyrics, ..State::default() }
    }

    #[test]
    fn the_sheet_follows_the_song_until_it_is_scrolled() {
        let (mut tui, state) = (Tui::new(), lyrics(50));
        assert_eq!(tui.synced(&state, 20.0, 40, 10).len(), 10);
        assert_eq!(tui.top, 18);
        tui.scroll_to(3);
        tui.synced(&state, 20.0, 40, 10);
        assert_eq!(tui.top, 3);
        tui.scroll_to(usize::MAX);
        tui.synced(&state, 20.0, 40, 10);
        assert_eq!((tui.top, tui.scroll), (42, Some(42)));
    }
}
