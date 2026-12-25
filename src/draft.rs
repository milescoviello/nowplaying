use std::path::PathBuf;

use crate::editor::{self, Tags};
use crate::lyrics::format_lrc;
use crate::state::{Line, State};
use crate::text;

struct Tap {
    line: usize,
    before: Option<f64>,
    untimed: Vec<(usize, f64)>,
}

pub struct Draft {
    pub key: String,
    pub title: String,
    pub texts: Vec<String>,
    pub shown: Vec<String>,
    pub times: Vec<Option<f64>>,
    pub cursor: usize,
    pub shifted: f64,
    pub changed: bool,
    path: PathBuf,
    tags: Tags,
    taps: Vec<Tap>,
}

fn kept_lines(sheet: &[&str]) -> Vec<usize> {
    let mut kept = Vec::new();
    for (index, _) in sheet.iter().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
        if !kept.is_empty() && sheet[index - 1].trim().is_empty() {
            kept.push(index - 1);
        }
        kept.push(index);
    }
    kept
}

fn words(lines: &[Line]) -> Vec<String> {
    lines.iter().map(|(_, words)| words.clone()).collect()
}

impl Draft {
    pub fn start(state: &State, position: f64) -> Result<Self, String> {
        let path = editor::target(state)?;
        let (texts, shown, times) = if state.lyrics.is_empty() {
            let written = text::lines(state.written_plain());
            let latin = Some(text::lines(&state.lyrics_plain)).filter(|latin| latin.len() == written.len());
            let kept = kept_lines(&written);
            let pick = |sheet: &[&str]| kept.iter().map(|index| sheet[*index].trim().to_string()).collect::<Vec<_>>();
            (pick(&written), pick(latin.as_ref().unwrap_or(&written)), vec![None; kept.len()])
        } else {
            let times = state.lyrics.iter().map(|(start, _)| Some(*start)).collect();
            (words(state.written_lines()), words(&state.lyrics), times)
        };
        if texts.is_empty() {
            return Err("no lyrics to sync: write them first".to_string());
        }
        let cursor = times.iter().position(|time| time.is_none_or(|time| time > position)).unwrap_or(times.len());
        Ok(Self {
            key: state.key.clone(),
            title: state.title.clone(),
            texts,
            shown,
            times,
            cursor,
            shifted: 0.0,
            changed: false,
            path,
            tags: editor::tags(state),
            taps: Vec::new(),
        })
    }

    pub fn tap(&mut self, position: f64) -> usize {
        let line = self.cursor;
        let Some(before) = self.times.get(line).copied() else { return 0 };
        let mut untimed = Vec::new();
        for (index, time) in self.times.iter_mut().enumerate() {
            let out_of_order = |start: f64| index < line && start > position || index > line && start < position;
            if let Some(start) = time.filter(|start| out_of_order(*start)) {
                untimed.push((index, start));
                *time = None;
            }
        }
        let clash = untimed.len();
        self.taps.push(Tap { line, before, untimed });
        self.times[line] = Some(position);
        self.cursor += 1;
        self.changed = true;
        clash
    }

    pub fn untap(&mut self) {
        let Some(tap) = self.taps.pop() else { return self.step(-1) };
        self.times[tap.line] = tap.before;
        for (index, start) in tap.untimed {
            self.times[index] = Some(start);
        }
        self.cursor = tap.line;
    }

    pub fn step(&mut self, lines: isize) {
        self.cursor = self.cursor.saturating_add_signed(lines).min(self.times.len());
    }

    pub fn shift(&mut self, seconds: f64) {
        let moved = |start: f64| (start + seconds).max(0.0);
        self.times.iter_mut().flatten().for_each(|start| *start = moved(*start));
        for tap in &mut self.taps {
            tap.before = tap.before.map(moved);
            tap.untimed.iter_mut().for_each(|(_, start)| *start = moved(*start));
        }
        self.shifted = ((self.shifted + seconds) * 1000.0).round() / 1000.0;
        self.changed = true;
    }

    pub fn left(&self) -> usize {
        self.times.iter().zip(&self.texts).filter(|(time, words)| time.is_none() && !words.is_empty()).count()
    }

    pub fn current(&self, position: f64) -> Option<usize> {
        self.times.iter().rposition(|time| time.is_some_and(|start| start <= position))
    }

    fn lrc(&self) -> String {
        let mut last = 0.0_f64;
        let timed = self.times.iter().zip(&self.texts).filter_map(|(time, words)| {
            last = last.max((*time)?);
            Some((last, words.clone()))
        });
        format_lrc(&timed.collect::<Vec<_>>(), &self.tags)
    }

    pub fn save(&mut self) -> Result<String, String> {
        let left = self.left();
        if left > 0 {
            return Err(format!("{left} line{} still to tap", text::plural(left)));
        }
        let said = editor::save_beside(&self.path, &self.lrc())?;
        self.changed = false;
        Ok(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(lines: &[(f64, &str)], position: f64) -> Draft {
        let lyrics = lines.iter().map(|(start, words)| (*start, words.to_string())).collect();
        let state = State { title: "T".into(), lyrics_file: "/x/T.lrc".into(), lyrics, ..State::default() };
        Draft::start(&state, position).ok().unwrap()
    }

    #[test]
    fn a_plain_sheet_keeps_one_blank_between_stanzas() {
        let state = State {
            title: "T".into(),
            lyrics_file: "/x/T.txt".into(),
            lyrics_plain: "\na\nb \n\n\nc\n\n".into(),
            ..State::default()
        };
        let draft = Draft::start(&state, 0.0).ok().unwrap();
        assert_eq!(draft.texts, ["a", "b", "", "c"]);
        assert_eq!((draft.cursor, draft.left()), (0, 3));
    }

    #[test]
    fn a_tap_out_of_order_can_be_taken_back() {
        let mut draft = draft(&[(1.0, "a"), (2.0, "b"), (3.0, "c")], 1.5);
        assert_eq!(draft.cursor, 1);
        assert_eq!(draft.tap(5.0), 1);
        assert_eq!((&draft.times[..], draft.cursor), (&[Some(1.0), Some(5.0), None][..], 2));
        draft.untap();
        assert_eq!((&draft.times[..], draft.cursor), (&[Some(1.0), Some(2.0), Some(3.0)][..], 1));
        draft.untap();
        assert_eq!(draft.cursor, 0);
    }

    #[test]
    fn a_shift_moves_every_line_and_the_taps() {
        let mut draft = draft(&[(0.05, "a"), (2.0, "b")], 0.0);
        draft.tap(0.5);
        draft.shift(-0.1);
        assert_eq!(draft.shifted, -0.1);
        assert!(draft.lrc().ends_with("[00:00.40]a\n[00:01.90]b\n"));
        draft.untap();
        assert_eq!(draft.times[0], Some(0.0));
    }

    #[test]
    fn nothing_is_saved_while_lines_are_left() {
        let mut draft = draft(&[(1.0, "a"), (2.0, "b")], 0.0);
        draft.times[1] = None;
        assert_eq!(draft.save().unwrap_err(), "1 line still to tap");
        assert_eq!(draft.current(9.0), Some(0));
    }
}
