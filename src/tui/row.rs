use std::fmt::Write;

use unicode_width::UnicodeWidthChar;

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub ink: Option<Rgb>,
    pub paper: Option<Rgb>,
    pub bold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    letter: char,
    style: Style,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row(Vec<Cell>);

#[derive(Clone, Copy, PartialEq)]
pub enum Colours {
    All,
    Indexed,
    None,
}

impl Style {
    pub const fn ink(ink: Rgb) -> Self {
        Self { ink: Some(ink), paper: None, bold: false }
    }

    pub const fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    pub const fn on(self, paper: Rgb) -> Self {
        Self { paper: Some(paper), ..self }
    }

    fn write(self, out: &mut String, colours: Colours) {
        out.push_str("\x1b[0");
        if self.bold {
            out.push_str(";1");
        }
        for (ground, colour) in [(38, self.ink), (48, self.paper)] {
            let Some([red, green, blue]) = colour else { continue };
            let _ = match colours {
                Colours::All => write!(out, ";{ground};2;{red};{green};{blue}"),
                Colours::Indexed => write!(out, ";{ground};5;{}", nearest([red, green, blue])),
                Colours::None => Ok(()),
            };
        }
        out.push('m');
    }
}

fn nearest([red, green, blue]: Rgb) -> u8 {
    let highest = red.max(green).max(blue);
    if highest - red.min(green).min(blue) < 10 {
        return match highest {
            0..8 => 16,
            248.. => 231,
            _ => 232 + (highest - 8) / 10,
        };
    }
    let level = |colour: u8| if colour < 75 { u8::from(colour >= 48) } else { (colour - 35) / 40 };
    16 + 36 * level(red) + 6 * level(green) + level(blue)
}

fn cells(letter: char) -> usize {
    letter.width().unwrap_or(0)
}

impl Row {
    pub fn new(text: &str, style: Style) -> Self {
        Self::default().then(text, style)
    }

    pub fn then(mut self, text: &str, style: Style) -> Self {
        self.0.extend(text.chars().filter(|letter| !letter.is_control()).map(|letter| Cell { letter, style }));
        self
    }

    pub fn joined(mut self, other: &Self) -> Self {
        self.0.extend(&other.0);
        self
    }

    pub fn join(rows: &[Self], between: &str) -> Self {
        let mut rows = rows.iter();
        let first = rows.next().cloned().unwrap_or_default();
        rows.fold(first, |joined, row| joined.then(between, Style::default()).joined(row))
    }

    pub fn width(&self) -> usize {
        self.0.iter().map(|cell| cells(cell.letter)).sum()
    }

    pub fn styled(mut self, style: Style) -> Self {
        self.0.iter_mut().for_each(|cell| cell.style = style);
        self
    }

    pub fn cropped(&self, width: usize) -> Self {
        let mut used = 0;
        let fits = self.0.iter().take_while(|cell| {
            used += cells(cell.letter);
            used <= width
        });
        Self(fits.copied().collect())
    }

    pub fn shortened(self, width: usize) -> Self {
        if self.width() <= width {
            return self;
        }
        let style = self.0.last().map_or_else(Style::default, |cell| cell.style);
        self.cropped(width.saturating_sub(1)).then(if width == 0 { "" } else { "…" }, style)
    }

    pub fn filled(self, width: usize) -> Self {
        let row = self.cropped(width);
        let left = width - row.width();
        row.then(&" ".repeat(left), Style::default())
    }

    fn trimmed(mut self) -> Self {
        while self.0.last().is_some_and(|cell| cell.letter.is_whitespace()) {
            self.0.pop();
        }
        self
    }

    pub fn centred(self, width: usize) -> Self {
        let row = self.trimmed().cropped(width);
        let left = " ".repeat((width - row.width()) / 2);
        Self::new(&left, Style::default()).joined(&row).filled(width)
    }

    fn words(&self) -> Vec<(usize, usize)> {
        let blank = |index: &usize| self.0[*index].letter.is_whitespace();
        let mut words = Vec::new();
        let mut start = 0;
        while start < self.0.len() {
            let letters = (start..self.0.len()).find(|index| !blank(index));
            let Some(letters) = letters else { break };
            let gap = (letters..self.0.len()).find(blank).unwrap_or(self.0.len());
            let end = (gap..self.0.len()).find(|index| !blank(index)).unwrap_or(self.0.len());
            words.push((start, end));
            start = end;
        }
        words
    }

    fn slice(&self, start: usize, end: usize) -> Self {
        Self(self.0[start..end].to_vec())
    }

    fn breaks(&self, width: usize) -> Vec<usize> {
        let mut breaks = Vec::new();
        let mut used = 0;
        for (start, end) in self.words() {
            let (whole, bare) = (self.slice(start, end), self.slice(start, end).trimmed());
            if bare.width() <= width.saturating_sub(used) {
                used += whole.width();
            } else if bare.width() > width {
                let mut from = start;
                breaks.extend(Some(start).filter(|start| *start > 0));
                used = 0;
                for (index, cell) in whole.0.iter().enumerate().map(|(offset, cell)| (start + offset, cell)) {
                    let letter = cells(cell.letter);
                    if used + letter > width && index > from {
                        breaks.push(index);
                        (from, used) = (index, 0);
                    }
                    used += letter;
                }
            } else {
                breaks.extend(Some(start).filter(|start| used > 0 && *start > 0));
                used = whole.width();
            }
        }
        breaks
    }

    pub fn wrapped(&self, width: usize) -> Vec<Self> {
        let breaks = self.breaks(width.max(1));
        let starts = std::iter::once(0).chain(breaks.iter().copied());
        let ends = breaks.iter().copied().chain([self.0.len()]);
        starts.zip(ends).map(|(start, end)| self.slice(start, end).trimmed()).collect()
    }

    pub fn encoded(&self, colours: Colours) -> String {
        let mut out = String::with_capacity(self.0.len() * 2);
        let mut style = None;
        for cell in &self.0 {
            if style != Some(cell.style) {
                cell.style.write(&mut out, colours);
                style = Some(cell.style);
            }
            out.push(cell.letter);
        }
        out + "\x1b[0m"
    }
}

pub fn centred_lines(rows: &[Row], width: usize) -> (Vec<Row>, Vec<usize>) {
    let (mut lines, mut starts) = (Vec::new(), Vec::new());
    for row in rows {
        starts.push(lines.len());
        lines.extend(row.wrapped(width).into_iter().map(|line| line.centred(width)));
    }
    (lines, starts)
}

pub fn mixed(colour: Rgb, other: Rgb, share: f64) -> Rgb {
    std::array::from_fn(|index| {
        let (from, to) = (f64::from(colour[index]), f64::from(other[index]));
        (from + (to - from) * share).round_ties_even() as u8
    })
}

pub fn dimmed(colour: Rgb, share: f64) -> Rgb {
    colour.map(|part| (f64::from(part) * share).round_ties_even() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(row: &Row) -> String {
        row.0.iter().map(|cell| cell.letter).collect()
    }

    fn wrapped(text: &str, width: usize) -> Vec<String> {
        Row::new(text, Style::default()).wrapped(width).iter().map(plain).collect()
    }

    #[test]
    fn words_wrap_and_long_ones_are_cut() {
        assert_eq!(wrapped("one two three", 7), ["one two", "three"]);
        assert_eq!(wrapped("a abcdefgh b", 3), ["a", "abc", "def", "gh", "b"]);
        assert_eq!(wrapped("日本語の歌", 4), ["日本", "語の", "歌"]);
        assert_eq!(wrapped("", 4), [""]);
    }

    #[test]
    fn rows_are_fitted_to_the_width() {
        let row = |text: &str| Row::new(text, Style::default());
        assert_eq!(plain(&row("abcdef").shortened(4)), "abc…");
        assert_eq!(plain(&row("日本語").shortened(4)), "日…");
        assert_eq!(plain(&row("ab ").centred(5)), " ab  ");
        assert_eq!(plain(&row("日本").filled(3)), "日 ");
    }

    #[test]
    fn styles_are_written_once_per_run() {
        let style = Style::ink([1, 2, 3]).bold();
        let row = Row::new("ab", style).then("c", Style::default());
        assert_eq!(row.encoded(Colours::All), "\x1b[0;1;38;2;1;2;3mab\x1b[0mc\x1b[0m");
        assert_eq!([[255, 0, 0], [0, 0, 0], [255, 255, 255], [128, 128, 128]].map(nearest), [196, 16, 231, 244]);
    }
}
