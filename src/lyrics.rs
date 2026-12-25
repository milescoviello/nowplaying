use std::sync::LazyLock;

use regex::Regex;

use crate::state::Line;
use crate::text;

static STAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d+):(\d{1,2})(?:[.:](\d{1,3}))?\]").expect("the pattern is valid"));
// Only the known names: a sheet's own "[Chorus: Someone]" is a line of lyrics.
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\[(ar|al|ti|au|by|length|offset|re|ve|tool|la|id):([^\]]*)\]$").expect("the pattern is valid")
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    pub synced: bool,
    pub source: String,
    pub plain: String,
    pub duration: f64,
}

impl Lyrics {
    pub fn available(&self) -> bool {
        !self.lines.is_empty() || !self.plain.is_empty()
    }
}

pub fn current(lines: &[Line], position: f64) -> Option<usize> {
    lines.partition_point(|(start, _)| *start <= position).checked_sub(1)
}

fn tag(text: &str, name: &str) -> Option<String> {
    let mut tags = text::lines(text).into_iter().filter_map(|line| TAG.captures(line.trim()));
    tags.rfind(|tag| tag[1].eq_ignore_ascii_case(name)).map(|tag| tag[2].trim().to_string())
}

fn length(text: &str) -> f64 {
    let Some((minutes, seconds)) = tag(text, "length").and_then(|length| {
        let (minutes, seconds) = length.split_once(':')?;
        Some((minutes.parse::<u32>().ok()?, seconds.parse::<f64>().ok()?))
    }) else {
        return 0.0;
    };
    f64::from(minutes) * 60.0 + seconds
}

fn start(stamp: &regex::Captures) -> f64 {
    let number = |index: usize| stamp.get(index).map_or(0.0, |digits| digits.as_str().parse().unwrap_or(0.0));
    let places = stamp.get(3).map_or(0, |digits| digits.len());
    number(1) * 60.0 + number(2) + number(3) / 10_f64.powi(places as i32)
}

pub fn parse_lrc(text: &str) -> Vec<Line> {
    let offset = tag(text, "offset").and_then(|offset| offset.parse::<f64>().ok()).unwrap_or(0.0) / 1000.0;
    let mut lines = Vec::new();
    for raw in text::lines(text) {
        let stamps: Vec<_> = STAMP.captures_iter(raw).collect();
        let Some(end) = stamps.last().and_then(|stamp| stamp.get(0)).map(|stamp| stamp.end()) else { continue };
        let words = raw[end..].trim();
        lines.extend(stamps.iter().map(|stamp| ((start(stamp) - offset).max(0.0), words.to_string())));
    }
    lines.sort_by(|one, other| one.0.total_cmp(&other.0));
    lines
}

pub fn format_lrc(lines: &[Line], tags: &[(&str, String)]) -> String {
    let mut out: Vec<String> = Vec::new();
    for (name, value) in tags.iter().filter(|(_, value)| !value.is_empty()) {
        out.push(format!("[{name}:{}]", value.replace('[', "(").replace(']', ")")));
    }
    for (start, words) in lines {
        let hundredths = (start.max(0.0) * 100.0).round_ties_even() as u64;
        out.push(format!("[{:02}:{:02}.{:02}]{words}", hundredths / 6000, hundredths / 100 % 60, hundredths % 100));
    }
    out.join("\n") + "\n"
}

pub fn parse_own(text: &str) -> Lyrics {
    let duration = length(text);
    let lines = parse_lrc(text);
    if !lines.is_empty() {
        let plain = lines.iter().map(|(_, words)| words.as_str()).collect::<Vec<_>>().join("\n");
        return Lyrics { lines, synced: true, source: "own".to_string(), plain, duration };
    }
    let sheet = text::lines(text).into_iter().filter(|line| !TAG.is_match(line.trim())).map(str::trim_end);
    let plain = sheet.collect::<Vec<_>>().join("\n").trim_matches('\n').to_string();
    let source = if plain.trim().is_empty() { "own-instrumental" } else { "own" };
    let plain = if source == "own" { plain } else { String::new() };
    Lyrics { source: source.to_string(), plain, duration, ..Lyrics::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(start: f64, words: &str) -> Line {
        (start, words.to_string())
    }

    #[test]
    fn stamps_offsets_and_repeats_are_read() {
        let text = "[offset:+500]\n[ar:X]\n[00:12.50][01:02.0]twice\n[00:01]one\n[0:00.250] zero \nno stamp";
        let expected = [line(0.0, "zero"), line(0.5, "one"), line(12.0, "twice"), line(61.5, "twice")];
        assert_eq!(parse_lrc(text), expected);
    }

    #[test]
    fn written_lyrics_read_back_the_same() {
        let lines = [line(0.0, "a"), line(61.23, ""), line(3725.5, "b [x]")];
        let text = format_lrc(&lines, &[("ti", "A [live]".to_string()), ("al", String::new())]);
        assert_eq!(text, "[ti:A (live)]\n[00:00.00]a\n[01:01.23]\n[62:05.50]b [x]\n");
        assert_eq!(parse_lrc(&text), lines);
    }

    #[test]
    fn an_own_file_is_synced_plain_or_instrumental() {
        let synced = parse_own("[length: 3:45.5]\n[00:01.00]a");
        assert!(synced.synced && synced.duration == 225.5 && synced.plain == "a");
        let plain = parse_own("[ar:X]\n\nVerse  \n[Chorus: Someone]\n\n");
        assert_eq!((plain.plain.as_str(), plain.source.as_str()), ("Verse\n[Chorus: Someone]", "own"));
        assert_eq!(parse_own("[ti:X]\n  \n").source, "own-instrumental");
    }

    #[test]
    fn the_current_line_has_started() {
        let lines = [line(1.0, "a"), line(2.0, "b"), line(2.0, "c")];
        assert_eq!([0.5, 1.0, 2.5].map(|at| current(&lines, at)), [None, Some(0), Some(2)]);
    }
}
