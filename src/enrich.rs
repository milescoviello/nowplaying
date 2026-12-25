use serde_json::Value;

use crate::{config, http};

const COVER_SIZE: &str = "600";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub artist: String,
    pub album: String,
    pub title: String,
    pub art_url: String,
    pub duration: f64,
    pub source: &'static str,
    pub position: f64,
    pub state: String,
}

impl Info {
    pub fn usable(&self) -> bool {
        !(self.title.is_empty() && self.album.is_empty() && self.art_url.is_empty())
    }

    pub fn playing(&self) -> bool {
        self.state == "playing"
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn first<'v>(values: &[&'v Value]) -> &'v str {
    values.iter().map(|value| text(value)).find(|text| !text.is_empty()).unwrap_or("")
}

fn session_state(track: &Value) -> String {
    text(&track["Player"]["state"]).to_lowercase()
}

fn plex_track(data: &Value, url: &str, token: &str) -> Option<Info> {
    let sessions = data["MediaContainer"]["Metadata"].as_array()?;
    let tracks = sessions.iter().filter(|session| session["type"] == "track");
    let track = tracks.min_by_key(|track| session_state(track) != "playing")?;
    let thumb = first(&[&track["thumb"], &track["parentThumb"]]);
    let scaled = [
        ("width", COVER_SIZE),
        ("height", COVER_SIZE),
        ("minSize", "1"),
        ("upscale", "0"),
        ("url", thumb),
        ("X-Plex-Token", token),
    ];
    let art_url =
        if thumb.is_empty() { String::new() } else { format!("{url}/photo/:/transcode?{}", http::query(&scaled)) };
    Some(Info {
        // grandparentTitle is the album's artist: "Various Artists" on a compilation.
        artist: first(&[&track["originalTitle"], &track["grandparentTitle"]]).to_string(),
        album: text(&track["parentTitle"]).to_string(),
        title: text(&track["title"]).to_string(),
        art_url,
        duration: track["duration"].as_f64().unwrap_or(0.0) / 1000.0,
        source: "plex",
        position: track["viewOffset"].as_f64().unwrap_or(0.0) / 1000.0,
        state: session_state(track),
    })
}

pub fn from_plex() -> Option<Info> {
    let settings = config::settings("plex.env");
    let setting = |name: &str| settings.iter().rfind(|(key, value)| key == name && !value.is_empty());
    let (url, token) = (&setting("PLEX_URL")?.1, &setting("PLEX_TOKEN")?.1);
    let headers = [("X-Plex-Token", token.as_str()), ("Accept", "application/json")];
    let data = http::json(&format!("{url}/status/sessions"), &headers).ok()?;
    plex_track(&data, url, token)
}

fn letters(text: &str) -> String {
    text.to_lowercase().chars().filter(|letter| crate::text::is_word(*letter)).collect()
}

fn matches(one: &str, other: &str) -> bool {
    let (one, other) = (letters(one), letters(other));
    !one.is_empty() && !other.is_empty() && (one.contains(&other) || other.contains(&one))
}

fn itunes_track(data: &Value, artist: &str, title: &str) -> Option<Info> {
    let fits = |hit: &&Value| matches(text(&hit["trackName"]), title) && matches(text(&hit["artistName"]), artist);
    let hit = data["results"].as_array()?.iter().find(fits)?;
    Some(Info {
        artist: artist.to_string(),
        album: text(&hit["collectionName"]).to_string(),
        title: title.to_string(),
        art_url: text(&hit["artworkUrl100"]).replace("100x100bb", "600x600bb"),
        duration: hit["trackTimeMillis"].as_f64().unwrap_or(0.0) / 1000.0,
        source: "itunes",
        ..Info::default()
    })
}

fn from_itunes(artist: &str, title: &str) -> Option<Info> {
    if artist.is_empty() || title.is_empty() {
        return None;
    }
    let term = format!("{artist} {title}");
    let query = http::query(&[("term", &term), ("media", "music"), ("entity", "song"), ("limit", "10")]);
    itunes_track(&http::json(&format!("https://itunes.apple.com/search?{query}"), &[]).ok()?, artist, title)
}

pub fn lookup(artist: &str, title: &str) -> Option<Info> {
    let plex = from_plex().filter(|info| info.usable() && matches(&info.title, title));
    plex.or_else(|| from_itunes(artist, title))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plex_gives_the_session_that_plays() {
        let data = json!({"MediaContainer": {"Metadata": [
            {"type": "episode", "title": "E"},
            {"type": "track", "title": "Paused", "Player": {"state": "paused"}},
            {"type": "track", "title": "On", "grandparentTitle": "Various Artists", "originalTitle": "X",
             "parentTitle": "Album", "thumb": "/t/1", "duration": 200500, "viewOffset": 15000,
             "Player": {"state": "Playing"}},
        ]}});
        let info = plex_track(&data, "http://plex", "secret").unwrap();
        assert_eq!((info.artist.as_str(), info.title.as_str(), info.position), ("X", "On", 15.0));
        assert!(info.playing() && info.duration == 200.5);
        assert!(
            info.art_url.starts_with("http://plex/photo/:/transcode?width=600&height=600&minSize=1&upscale=0&url=%2F")
        );
        assert_eq!(plex_track(&json!({"MediaContainer": {}}), "", ""), None);
    }

    #[test]
    fn an_itunes_hit_must_name_the_artist_and_the_title() {
        let data = json!({"results": [
            {"trackName": "Song", "artistName": "Someone Else", "collectionName": "Wrong"},
            {"trackName": "Song (Deluxe)", "artistName": "The Artist", "collectionName": "Right",
             "artworkUrl100": "https://x/100x100bb.jpg", "trackTimeMillis": 1500},
        ]});
        let info = itunes_track(&data, "Artist", "Song").unwrap();
        assert_eq!((info.album.as_str(), info.art_url.as_str()), ("Right", "https://x/600x600bb.jpg"));
        assert_eq!(itunes_track(&data, "Nobody", "Song"), None);
    }
}
