use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use crate::process;

const SEPARATOR: char = '\x1f';
const FIELDS: [&str; 8] = [
    "{{status}}",
    "{{artist}}",
    "{{title}}",
    "{{album}}",
    "{{mpris:length}}",
    "{{position}}",
    "{{mpris:artUrl}}",
    // Two windows of one browser share a name, and a control sent by name reaches either.
    "{{playerInstance}}",
];
pub const FOLLOW: [&str; 5] =
    ["--all-players", "--follow", "metadata", "--format", "{{playerName}} {{status}} {{artist}} {{title}}"];

const LANDING_PAGES: [&str; 13] = [
    "plex",
    "youtube",
    "youtube music",
    "spotify",
    "soundcloud",
    "bandcamp",
    "jellyfin",
    "emby",
    "navidrome",
    "twitch",
    "vimeo",
    "netflix",
    "new tab",
];

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

static GLYPHS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[\s▶⏸⏹⏯●♪♫‖]+"));
static UNREAD_COUNT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\(\d+\)\s*"));
static FIREFOX_PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)^\w+ is playing media$"));
static PLEX_EPISODE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bS\d+\s*·\s*E\d+\b"));
static SITE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\s*[-|–]\s*(YouTube( Music)?|Spotify|SoundCloud|Bandcamp|Vimeo|Twitch)\s*$"));
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?i)\s*[\(\[]\s*(?:",
        r"official(?:\s+(?:music\s+)?(?:video|audio|visualizer|lyric\w*))?|",
        r"lyrics?(?:\s+video)?|audio|video|visuali[sz]er|hd|hq|4k|8k|",
        r"full\s+album|music\s+video|explicit|clean|remaster(?:ed)?(?:\s*\d{4})?|",
        r"with\s+lyrics|closed\s+captions?|cc",
        r")\s*[\)\]]"
    ))
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s{2,}"));

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub status: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration: f64,
    pub position: f64,
    pub art_url: String,
    pub player: String,
}

impl Now {
    pub fn playing(&self) -> bool {
        self.status.eq_ignore_ascii_case("playing")
    }

    pub fn stopped(&self) -> bool {
        self.status.eq_ignore_ascii_case("stopped")
    }

    pub fn key(&self) -> String {
        format!("{}|{}", self.artist.to_lowercase(), self.title.to_lowercase())
    }

    pub fn usable(&self) -> bool {
        if self.title.is_empty() || FIREFOX_PLACEHOLDER.is_match(&self.title) || PLEX_EPISODE.is_match(&self.title) {
            return false;
        }
        let landing_page = LANDING_PAGES.contains(&self.title.to_lowercase().as_str());
        !self.artist.is_empty() || !landing_page && (self.duration > 0.0 || self.title.chars().count() > 3)
    }

    fn rank(&self) -> u8 {
        match (self.usable() && !self.stopped(), self.playing()) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        }
    }
}

pub fn clean_title(raw: &str) -> String {
    let title = GLYPHS.replace(raw, "");
    let title = UNREAD_COUNT.replace(title.trim(), "").into_owned();
    let title = SITE.replace(&title, "").into_owned();
    let title = NOISE.replace_all(&title, "").into_owned();
    SPACES.replace_all(&title, " ").trim_matches([' ', '-', '–', '—']).to_string()
}

fn split_artist_title(artist: &str, title: &str) -> (String, String) {
    let title = clean_title(title);
    if !artist.is_empty() {
        return (artist.to_string(), title);
    }
    let halves = [" - ", " – ", " — ", " ~ ", " | "].iter().filter_map(|separator| title.split_once(separator));
    let mut halves = halves.map(|(artist, title)| (artist.trim(), title.trim()));
    match halves.find(|(artist, title)| !artist.is_empty() && !title.is_empty()) {
        Some((artist, title)) => (artist.to_string(), title.to_string()),
        None => (String::new(), title),
    }
}

fn seconds(microseconds: &str) -> f64 {
    microseconds.parse::<f64>().map_or(0.0, |value| (value / 1_000_000.0).max(0.0))
}

fn parse(line: &str) -> Option<Now> {
    let mut fields = line.split(SEPARATOR).map(str::trim).chain(std::iter::repeat(""));
    let [status, artist, title, album, length, position, art_url, player] =
        std::array::from_fn(|_| fields.next().unwrap_or(""));
    let (artist, title) = split_artist_title(artist, title);
    (!title.is_empty()).then(|| Now {
        status: if status.is_empty() { "Stopped" } else { status }.to_string(),
        artist,
        title,
        album: album.to_string(),
        duration: seconds(length),
        position: seconds(position),
        art_url: art_url.to_string(),
        player: player.to_string(),
    })
}

fn choose(output: &str) -> Option<Now> {
    output.lines().filter_map(parse).min_by_key(Now::rank)
}

pub fn poll() -> Option<Now> {
    let format = FIELDS.join(&SEPARATOR.to_string());
    let output =
        process::text("playerctl", &["--all-players", "metadata", "--format", &format], Duration::from_secs(3))?;
    choose(&output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(fields: &[&str]) -> String {
        fields.join("\x1f")
    }

    #[test]
    fn titles_lose_their_decoration() {
        for (raw, clean) in [
            ("▶ Some Artist - Some Song (Official Video)", "Some Artist - Some Song"),
            ("(12) A Song [Lyrics] - YouTube", "A Song"),
            ("Song (Remastered 2011)", "Song"),
            ("Song (Live at Home) | Spotify", "Song (Live at Home)"),
            ("Song  (HD)  Part 2", "Song Part 2"),
        ] {
            assert_eq!(clean_title(raw), clean);
        }
    }

    #[test]
    fn a_page_title_gives_artist_and_title() {
        assert_eq!(split_artist_title("", "A – B - C"), ("A – B".to_string(), "C".to_string()));
        assert_eq!(split_artist_title("", "Only a title"), (String::new(), "Only a title".to_string()));
        assert_eq!(split_artist_title("X", "A - B"), ("X".to_string(), "A - B".to_string()));
    }

    #[test]
    fn front_pages_and_episodes_are_no_tracks() {
        let now = |artist: &str, title: &str, duration| Now {
            artist: artist.to_string(),
            title: title.to_string(),
            duration,
            ..Now::default()
        };
        assert!(!now("", "YouTube", 200.0).usable());
        assert!(!now("", "Firefox is playing media", 0.0).usable());
        assert!(!now("Show", "Show - S1 · E10", 0.0).usable());
        assert!(!now("", "abc", 0.0).usable());
        assert!(now("", "abc", 10.0).usable() && now("X", "Plex", 0.0).usable());
    }

    #[test]
    fn the_playing_track_wins_over_a_paused_one() {
        let paused = line(&["Paused", "A", "Old", "", "1000000", "0", "", "firefox.instance_1"]);
        let playing = line(&["Playing", "B", "New", "Album", "200000000", "1500000", "file:///a", "vlc"]);
        let now = choose(&format!("{paused}\n{playing}\n")).unwrap();
        assert_eq!((now.title.as_str(), now.position, now.duration), ("New", 1.5, 200.0));
        assert_eq!(now.player, "vlc");
        assert_eq!(choose(&line(&["Playing", "", ""])), None);
    }
}
