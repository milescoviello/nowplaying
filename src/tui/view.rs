use std::time::{Duration, Instant};

use super::accent::{self, PLAIN};
use super::row::{Rgb, Row, Style, centred_lines, dimmed};
use super::{Link, Tui};
use crate::config;
use crate::state::State;

const SWITCH: Duration = Duration::from_secs(15);
const BUTTON_GAP: usize = 8;
const SIDES: usize = 6;
const WIDE: usize = 90;

const WHITE: Rgb = [255, 255, 255];
const ALARM: Rgb = [0xe0, 0x6c, 0x75];
const IDLE_BORDER: Rgb = [0x4a, 0x4a, 0x4a];
const TROUGH: Style = Style::ink([0x3a, 0x3a, 0x3a]);
const NOTE: Style = Style::ink([0xe5, 0xc0, 0x7b]);
pub const TITLE: Style = Style::ink(WHITE).bold();
pub const SHEET: Style = Style::ink([0xb4, 0xb4, 0xb4]);
pub const QUIET: Style = Style::ink([0x78, 0x78, 0x78]);
const BARE: Style = Style { ink: None, paper: None, bold: false };

pub const SOURCES: [(&str, &str, &str); 4] = [
    ("mpris", "Player", "Player metadata only. Nothing is recorded."),
    ("auto", "Auto", "Player metadata when a player has it, else listens: speaker output or the mic."),
    ("loopback", "Speaker", "Identify whatever this machine is playing by listening to its output."),
    ("mic", "Mic", "Identify whatever is playing in the room through the microphone."),
];
const KEYS: [(&str, &str); 13] = [
    ("space", "play / pause"),
    ("n  p", "next / previous track"),
    ("1-4", "pick the source"),
    ("o", "original script / Latin letters"),
    ("h", "pin the homelab readout"),
    ("v", "visualizer (listens to the speaker output)"),
    ("e", "write the lyrics, or fix them, in $EDITOR"),
    ("s", "sync the lyrics to the track, a tap a line"),
    ("↑↓ j k", "scroll the lyrics"),
    ("PgUp PgDn", "a page at a time"),
    ("Home End", "to the top or bottom"),
    ("?", "this list"),
    ("q", "quit"),
];
const SYNC_KEYS: [(&str, &str); 8] = [
    ("enter", "the marked line starts now"),
    ("backspace", "take the last tap back"),
    ("↑↓ j k", "move the marker"),
    ("← →", "the track back or on 5 s"),
    ("0", "the track back to the start"),
    ("- +", "every line a tenth of a second earlier or later"),
    ("w", "save"),
    ("esc", "leave without saving"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Help,
    Sync,
    Idle,
    NoIdle,
    Synced,
    Plain,
    Message,
}

fn minutes(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn cost(source: &str) -> String {
    match source {
        "mpris" => "No audio capture.".to_string(),
        "auto" => "Listens when no player describes the track: sent to Shazam, recording indicator on.".to_string(),
        "loopback" => "Listening to the speaker output: sent to Shazam, recording indicator on.".to_string(),
        "mic" => "Listening through the mic: sent to Shazam, recording indicator on.".to_string(),
        device => format!("Listening to {device}: sent to Shazam, recording indicator on."),
    }
}

fn header(state: &State, width: usize) -> Vec<Row> {
    let together = |parts: [&String; 2]| {
        parts.into_iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join("  ·  ")
    };
    let mut rows = vec![Row::new(&state.title, TITLE)];
    let byline = together([&state.artist, &state.album]).to_uppercase();
    let about = together([&state.player, &state.source_label]);
    rows.extend(
        [(byline, SHEET), (about, QUIET)]
            .iter()
            .filter(|(text, _)| !text.is_empty())
            .map(|(text, style)| Row::new(text, *style)),
    );
    rows.push(Row::default());
    rows.into_iter().map(|row| row.shortened(width)).collect()
}

fn progress(state: &State, position: f64, accent: Rgb, width: usize) -> Row {
    if state.duration <= 0.0 {
        return Row::new(&minutes(position), QUIET);
    }
    let position = position.min(state.duration);
    let (at, whole) = (minutes(position), minutes(state.duration));
    let bar = width.saturating_sub(at.len() + whole.len() + 2);
    let halves = (bar as f64 * 2.0 * position / state.duration) as usize;
    let (full, half) = (halves / 2, halves % 2);
    let gap = usize::from(half == 0 && full > 0 && full < bar);
    let done = "━".repeat(full) + &"╸".repeat(half);
    let left = "╺".repeat(gap) + &"━".repeat(bar - full - half - gap);
    Row::new(&at, QUIET)
        .then(" ", BARE)
        .then(&done, Style::ink(accent))
        .then(&left, TROUGH)
        .then(" ", BARE)
        .then(&whole, QUIET)
}

fn placeholder(text: &str, explanation: &str, width: usize, height: usize, style: Style) -> Vec<Row> {
    let mut items = vec![Row::new(text, style)];
    items.extend(Some(explanation).filter(|text| !text.is_empty()).map(|text| Row::new(text, QUIET)));
    let (rows, _) = centred_lines(&items, width);
    let above = height.saturating_sub(rows.len()) / 2;
    std::iter::repeat_n(Row::default(), above).chain(rows).collect()
}

fn trouble(state: &State, link: Link) -> (&'static str, String) {
    match link {
        Link::Connecting => ("Connecting…", String::new()),
        Link::Down => ("nowplaying is not running", config::START_HINT.to_string()),
        Link::Quiet => {
            let silence = super::STALE.as_secs();
            ("nowplaying is not responding", format!("No word from the daemon in {silence} s."))
        }
        Link::Up if state.title.is_empty() => match state.status.as_str() {
            "error" => ("Nothing playing", state.message.clone()),
            "searching" => ("Nothing playing", "listening…".to_string()),
            _ => ("Nothing playing", String::new()),
        },
        Link::Up if state.message.is_empty() => ("Looking up lyrics…", String::new()),
        Link::Up => ("No lyrics", state.message.clone()),
    }
}

impl Tui {
    pub fn cap(&self, key: &str, label: &str, style: Style) -> Row {
        Row::new(key, Style::ink(self.accent).bold()).then(" ", BARE).then(label, style)
    }

    pub fn view(&self, state: &State, link: Link) -> View {
        let up = link == Link::Up;
        match () {
            () if self.help => View::Help,
            () if self.draft.is_some() && up => View::Sync,
            () if up && (state.idle_active || self.pinned) && !state.idle_kind.is_empty() => View::Idle,
            () if up && self.pinned => View::NoIdle,
            () if up && !state.title.is_empty() && !state.lyrics.is_empty() => View::Synced,
            () if up && !state.title.is_empty() && !state.lyrics_plain.is_empty() => View::Plain,
            () => View::Message,
        }
    }

    fn take_accent(&mut self, state: &State, live: bool) {
        let cover = if live { state.cover_file.as_str() } else { "" };
        if cover != self.cover {
            self.accent = if cover.is_empty() { PLAIN } else { accent::of_cover(cover) };
            self.cover = cover.to_string();
        }
    }

    pub fn render(&mut self, width: usize, height: usize) -> Vec<Row> {
        let (state, link) = self.daemon();
        let (position, live, view) =
            (state.position(), link == Link::Up && !state.title.is_empty(), self.view(&state, link));
        self.take_accent(&state, live);
        self.listen(self.visualizer && live && state.playing);
        let (inside, room) = (width.saturating_sub(SIDES), height.saturating_sub(2));
        let bars = self.listener.started() && view != View::Help;
        let beside = bars && inside >= WIDE;
        let sheet = (state.key.clone(), state.lyrics.len(), view);
        if sheet != self.sheet {
            (self.sheet, self.scroll) = (sheet, None);
        }
        let top = if live { header(&state, inside) } else { Vec::new() };
        let foot = self.footer(&state, link, view, position, (inside, height), bars && !beside);
        let left = room.saturating_sub(top.len() + foot.len());
        let mut body = if beside {
            self.beside(&state, link, view, position, inside, left)
        } else {
            self.body(&state, link, view, position, inside, left)
        };
        body.resize(left, Row::default());
        let mut rows: Vec<Row> = top.into_iter().chain(body).chain(foot).collect();
        rows.resize(room, Row::default());
        self.framed(rows, &state, link, view, width)
    }

    pub fn body(
        &mut self,
        state: &State,
        link: Link,
        view: View,
        position: f64,
        width: usize,
        height: usize,
    ) -> Vec<Row> {
        match view {
            View::Help => self.help(width),
            View::Sync => self.syncing(state, position, width, height),
            View::Idle => {
                let style = if state.idle_ok { TITLE } else { Style::ink(ALARM).bold() };
                placeholder(&state.idle_line1, &state.idle_line2, width, height, style)
            }
            View::NoIdle => placeholder("No homelab readout", "The daemon has none to show.", width, height, TITLE),
            View::Synced => self.synced(state, position, width, height),
            View::Plain => self.plain(state, width, height),
            View::Message => {
                let (text, explanation) = trouble(state, link);
                placeholder(text, &explanation, width, height, TITLE)
            }
        }
    }

    pub fn message(&self, text: &str, explanation: &str, width: usize, height: usize) -> Vec<Row> {
        placeholder(text, explanation, width, height, TITLE)
    }

    fn help(&self, width: usize) -> Vec<Row> {
        let entry = |(key, what): &(&str, &str)| (key.to_string(), Row::new(what, BARE));
        let blank = || (String::new(), Row::default());
        let mut entries: Vec<_> = KEYS.iter().map(entry).collect();
        entries.extend([blank(), (String::new(), Row::new("While syncing", TITLE))]);
        entries.extend(SYNC_KEYS.iter().map(entry));
        entries.push(blank());
        let sources = (1..).zip(&SOURCES);
        entries.extend(sources.map(|(number, (_, label, hint))| (format!("{number} {label}"), Row::new(hint, QUIET))));
        let key_width = entries.iter().map(|(key, _)| Row::new(key, BARE).width()).max().unwrap_or(0);
        let widest = entries.iter().map(|(_, what)| what.width()).max().unwrap_or(0);
        let what_width = widest.min(width.saturating_sub(key_width + 2)).max(1);
        let indent = " ".repeat(width.saturating_sub(key_width + 2 + what_width) / 2);
        let mut rows = vec![Row::default()];
        for (key, what) in entries {
            for (index, line) in what.wrapped(what_width).iter().enumerate() {
                let key = Row::new(if index == 0 { &key } else { "" }, Style::ink(self.accent).bold());
                rows.push(Row::new(&indent, BARE).joined(&key.filled(key_width + 2)).joined(line));
            }
        }
        rows
    }

    fn sources(&mut self, state: &State) -> (Row, Row) {
        let settled = |(source, at): &(String, Instant)| *source == state.source_pref || at.elapsed() > SWITCH;
        self.requested = self.requested.take().filter(|request| !settled(request));
        let chosen = Style::ink([0x1a, 0x1a, 0x1a]).on(self.accent).bold();
        let caps: Vec<Row> = (1..)
            .zip(&SOURCES)
            .map(|(number, (value, label, _))| {
                let style = if *value == state.source_pref { chosen } else { BARE };
                self.cap(&number.to_string(), &format!(" {label} "), style)
            })
            .collect();
        let mut note = cost(&state.source_pref);
        if self.listener.started() || state.vis_listening {
            note = match state.source_pref.as_str() {
                "mpris" => "The visualizer listens to the speaker output: recording indicator on, nothing leaves this \
                            machine."
                    .to_string(),
                _ => note + " The visualizer listens too, locally.",
            };
        }
        let note = match self.requested {
            Some(_) => Row::new("switching…", Style::ink(self.accent)),
            None => Row::new(&note, QUIET),
        };
        (Row::new("Source  ", QUIET).joined(&Row::join(&caps, "  ")), note)
    }

    fn footer(
        &mut self,
        state: &State,
        link: Link,
        view: View,
        position: f64,
        (width, height): (usize, usize),
        bars: bool,
    ) -> Vec<Row> {
        let live = link == Link::Up && !state.title.is_empty();
        let mut rows = vec![Row::default()];
        if bars {
            rows.extend(self.bars((height.saturating_sub(2) / 6).clamp(3, 8), width));
        }
        if live {
            rows.push(progress(state, position, self.accent, width));
        }
        let mut buttons = Vec::new();
        if live && !state.player.is_empty() {
            let keys = [("p", "previous"), ("space", if state.playing { "pause" } else { "play" }), ("n", "next")];
            buttons.push(Row::join(&keys.map(|(key, label)| self.cap(key, label, BARE)), "   "));
        }
        let mut note = None;
        if link == Link::Up && !state.source_pref.is_empty() && view != View::Sync {
            let (sources, cost) = self.sources(state);
            buttons.push(sources);
            note = Some(cost);
        }
        let side_by_side = Row::join(&buttons, &" ".repeat(BUTTON_GAP));
        if side_by_side.width() <= width && !buttons.is_empty() {
            buttons = vec![side_by_side];
        }
        if view == View::Sync {
            buttons.extend(self.sync_keys());
        }
        buttons.extend(note);
        rows.extend(centred_lines(&buttons, width).0);
        rows
    }

    fn subtitle(&self, state: &State, link: Link, view: View) -> Row {
        if let Some((text, _)) = self.flash.as_ref().filter(|(_, until)| Instant::now() < *until) {
            return Row::new(text, NOTE);
        }
        let mut hints = Vec::new();
        if self.has_scripts(state, view) {
            hints.push(("o", if self.original { "Latin letters" } else { "original script" }));
        }
        if view != View::Sync && self.pinned {
            hints.push(("h", "unpin"));
        } else if view != View::Sync && link == Link::Up && !state.idle_kind.is_empty() {
            hints.push(("h", "homelab"));
        }
        if matches!(view, View::Synced | View::Plain | View::Message) && link == Link::Up && !state.title.is_empty() {
            hints.push(("v", if self.visualizer { "hide visualizer" } else { "visualizer" }));
            let own = !state.lyrics_file.is_empty();
            hints.extend(own.then_some(("e", "edit lyrics")));
            hints.extend((own && view != View::Message).then_some(("s", "sync")));
        }
        hints.extend([("?", if self.help { "close" } else { "keys" }), ("q", "quit")]);
        let caps: Vec<Row> = hints.iter().map(|(key, label)| self.cap(key, label, QUIET)).collect();
        Row::join(&caps, "   ")
    }

    fn border(&self, state: &State, link: Link, view: View) -> Rgb {
        match () {
            () if view == View::Idle && !state.idle_ok => ALARM,
            () if link != Link::Up || state.title.is_empty() => IDLE_BORDER,
            () if state.playing => self.accent,
            () => dimmed(self.accent, 0.55),
        }
    }

    fn framed(&self, rows: Vec<Row>, state: &State, link: Link, view: View, width: usize) -> Vec<Row> {
        let border = Style::ink(self.border(state, link, view));
        let edge = |left: &str, text: &Row, right: &str| {
            let room = width.saturating_sub(4);
            let text = Row::new(" ", border).joined(text).then(" ", border).cropped(room);
            let around = room - text.width();
            let before = format!("{left}─{}", "─".repeat(around / 2));
            Row::new(&before, border)
                .joined(&text)
                .then(&format!("{}─{right}", "─".repeat(around - around / 2)), border)
        };
        let side = |row: Row| {
            let row = Row::new("  ", BARE).joined(&row.filled(width.saturating_sub(SIDES))).then("  ", BARE);
            Row::new("│", border).joined(&row).then("│", border)
        };
        let top = edge("╭", &Row::new("nowplaying", border), "╮");
        let bottom = edge("╰", &self.subtitle(state, link, view), "╯");
        std::iter::once(top).chain(rows.into_iter().map(side)).chain([bottom]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_shown_short() {
        assert_eq!([0.0, 65.9, 3725.0, -1.0].map(minutes), ["0:00", "1:05", "1:02:05", "0:00"]);
    }

    #[test]
    fn the_view_follows_the_daemon() {
        let mut tui = Tui::new();
        let mut state = State { title: "T".into(), lyrics_plain: "a".into(), ..State::default() };
        assert_eq!(tui.view(&state, Link::Down), View::Message);
        assert_eq!(tui.view(&state, Link::Up), View::Plain);
        state.lyrics.push((0.0, "a".into()));
        assert_eq!(tui.view(&state, Link::Up), View::Synced);
        tui.pinned = true;
        assert_eq!(tui.view(&state, Link::Up), View::NoIdle);
        state.idle_kind = "fleet".into();
        assert_eq!(tui.view(&state, Link::Up), View::Idle);
        tui.help = true;
        assert_eq!(tui.view(&state, Link::Up), View::Help);
    }

    #[test]
    fn every_frame_fills_the_window() {
        let mut tui = Tui::new();
        for (width, height) in [(80, 24), (200, 50), (40, 12), (12, 4), (3, 2)] {
            let rows = tui.render(width, height);
            assert_eq!(rows.len(), height, "{width}x{height}");
            assert!(rows.iter().all(|row| width < 12 || row.width() == width), "{width}x{height}");
        }
    }
}
