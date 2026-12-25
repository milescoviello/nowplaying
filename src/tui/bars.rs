use super::row::{Row, Style, dimmed, mixed};
use super::view::View;
use super::{Link, Tui};
use crate::spectrum::Bar;
use crate::state::State;

const EIGHTHS: [&str; 9] = ["  ", "▁▁", "▂▂", "▃▃", "▄▄", "▅▅", "▆▆", "▇▇", "██"];
const BAR_WIDTH: usize = 2;
const GAP: usize = 3;

fn cell(top: usize, mark: usize, row: usize) -> (&'static str, bool) {
    let filled = top.saturating_sub(row * 8);
    match filled {
        8.. => ("█▉", false),
        _ if mark / 8 == row && mark >= top => (if mark % 8 >= 4 { "▔▔" } else { "▁▁" }, true),
        _ => (EIGHTHS[filled], false),
    }
}

impl Tui {
    pub fn bars(&mut self, rows: usize, width: usize) -> Vec<Row> {
        let count = width / BAR_WIDTH;
        let samples = self.listener.latest();
        let bars = match &samples {
            Some(samples) => self.spectrum.bars(samples, count).to_vec(),
            None => vec![Bar::default(); count],
        };
        let eighths = |share: f64| (share * (rows * 8) as f64).round_ties_even() as usize;
        let cap = Style::ink(mixed(self.accent, [255; 3], 0.35));
        let drawn = (0..rows).rev().map(|row| {
            let share = 0.62 + 0.38 * row as f64 / rows.saturating_sub(1).max(1) as f64;
            let ink = Style::ink(dimmed(self.accent, share));
            let indent = Row::new(&" ".repeat((width - count * BAR_WIDTH) / 2), Style::default());
            bars.iter().fold(indent, |line, bar| {
                let (text, is_cap) = cell(eighths(bar.level), eighths(bar.cap).min(rows * 8 - 1), row);
                line.then(text, if is_cap { cap } else { ink })
            })
        });
        drawn.collect()
    }

    pub fn beside(
        &mut self,
        state: &State,
        link: Link,
        view: View,
        position: f64,
        width: usize,
        height: usize,
    ) -> Vec<Row> {
        let right = width * 9 / 20;
        let left = width - right - GAP;
        let mut sheet = self.body(state, link, view, position, left, height);
        sheet.resize(height, Row::default());
        let bars = self.bars(height, right);
        sheet.into_iter().zip(bars).map(|(line, bars)| line.filled(left + GAP).joined(&bars)).collect()
    }

    pub fn listen(&mut self, wanted: bool) {
        if self.listener.died() {
            self.listener.stop();
            self.visualizer = false;
            self.say("the visualizer lost the speaker output");
        } else if wanted && !self.listener.started() {
            if let Err(why) = self.listener.start() {
                self.visualizer = false;
                self.say(why);
            }
        } else if !wanted && self.listener.started() {
            self.listener.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_fills_its_cells_and_its_cap_floats() {
        assert_eq!([0, 1, 2].map(|row| cell(12, 18, row)), [("█▉", false), ("▄▄", false), ("▁▁", true)]);
        assert_eq!(cell(0, 0, 0), ("▁▁", true));
        assert_eq!(cell(12, 14, 1), ("▔▔", true));
    }
}
