use std::path::PathBuf;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::lyrics::{Lyrics, parse_lrc};
use crate::state::Line;
use crate::{clock, config, http};

const API: &str = "https://lrclib.net/api";

pub struct Wanted<'w> {
    pub artist: &'w str,
    pub title: &'w str,
    pub album: &'w str,
    pub duration: f64,
}

pub fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

fn from_payload(payload: &Value) -> Lyrics {
    let (synced, plain) = (text(&payload["syncedLyrics"]), text(&payload["plainLyrics"]));
    let duration = payload["duration"].as_f64().unwrap_or(0.0);
    let source = match (synced.is_empty() && plain.is_empty(), payload["instrumental"] == true) {
        (false, _) => "lrclib",
        (true, true) => "lrclib-instrumental",
        (true, false) => "",
    };
    Lyrics { lines: parse_lrc(&synced), synced: !synced.is_empty(), source: source.to_string(), plain, duration }
}

fn from_cache(entry: &Value) -> Option<Lyrics> {
    let miss = entry["miss"] == true;
    if miss && clock::wall() - entry["checked_at"].as_f64().unwrap_or(0.0) >= config::LYRICS_MISS_TTL {
        return None;
    }
    let lines: Vec<Line> = serde_json::from_value(entry.get("lines").cloned().unwrap_or(json!([]))).ok()?;
    Some(Lyrics {
        lines,
        synced: entry["synced"] == true,
        source: text(&entry["source"]),
        plain: text(&entry["plain"]),
        duration: entry["duration"].as_f64().unwrap_or(0.0),
    })
}

fn cache_file(wanted: &Wanted) -> PathBuf {
    let (artist, title) = (wanted.artist.to_lowercase(), wanted.title.to_lowercase());
    let key = format!("{}|{}|{}", artist.trim(), title.trim(), wanted.duration as u64);
    config::lyrics_cache_dir().join(format!("{}.json", hash(&key)))
}

fn exact(wanted: &Wanted) -> Result<Lyrics, ureq::Error> {
    let duration = (wanted.duration.round_ties_even() as u64).to_string();
    let mut fields = vec![("artist_name", wanted.artist), ("track_name", wanted.title)];
    if !wanted.album.is_empty() {
        fields.push(("album_name", wanted.album));
    }
    if wanted.duration > 0.0 {
        fields.push(("duration", &duration));
    }
    http::json(&format!("{API}/get?{}", http::query(&fields)), &[]).map(|payload| from_payload(&payload))
}

fn closest(hits: &Value, duration: f64) -> Option<&Value> {
    let away = |hit: &Value| match duration > 0.0 {
        true => (hit["duration"].as_f64().unwrap_or(0.0) - duration).abs(),
        false => 0.0,
    };
    let synced = |hit: &Value| hit["syncedLyrics"].as_str().is_some_and(|lyrics| !lyrics.is_empty());
    let order =
        |one: &&Value, other: &&Value| synced(other).cmp(&synced(one)).then_with(|| away(one).total_cmp(&away(other)));
    hits.as_array()?.iter().min_by(order)
}

fn search(wanted: &Wanted) -> Result<Option<Lyrics>, ureq::Error> {
    // An empty artist_name matches nothing, so a bare page title is searched as free text.
    let query = match wanted.artist.is_empty() {
        true => http::query(&[("q", wanted.title)]),
        false => http::query(&[("artist_name", wanted.artist), ("track_name", wanted.title)]),
    };
    let hits = http::json(&format!("{API}/search?{query}"), &[])?;
    Ok(closest(&hits, wanted.duration).map(from_payload))
}

fn remember(file: PathBuf, found: &Lyrics) {
    let entry = match found.available() {
        true => json!({"lines": found.lines, "synced": found.synced, "source": found.source, "plain": found.plain,
                       "duration": found.duration}),
        false => json!({"miss": true, "checked_at": clock::wall(), "source": found.source,
                        "duration": found.duration}),
    };
    let _ = std::fs::create_dir_all(config::lyrics_cache_dir());
    let _ = std::fs::write(file, entry.to_string());
}

pub fn fetch(wanted: &Wanted) -> Lyrics {
    let file = cache_file(wanted);
    let cached = std::fs::read(&file).ok().and_then(|entry| serde_json::from_slice(&entry).ok());
    if let Some(known) = cached.as_ref().and_then(from_cache) {
        return known;
    }
    // Only a definite "not there" is remembered: a timeout would hide the lyrics for a day.
    let (mut found, mut answered) = match exact(wanted) {
        Ok(found) => (found, true),
        Err(error) => (Lyrics::default(), http::missing(&error)),
    };
    if !found.available() {
        match search(wanted) {
            Ok(Some(hit)) => found = hit,
            Ok(None) => {}
            Err(_) => answered = false,
        }
    }
    if found.available() || answered {
        remember(file, &found);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synced_hit_wins_and_then_the_closest_length() {
        let hits = json!([
            {"id": 1, "duration": 200.0, "plainLyrics": "a"},
            {"id": 2, "duration": 260.0, "syncedLyrics": "[00:01.00]a"},
            {"id": 3, "duration": 203.0, "syncedLyrics": "[00:01.00]b"},
        ]);
        assert_eq!(closest(&hits, 201.0).unwrap()["id"], 3);
        assert_eq!(closest(&hits, 0.0).unwrap()["id"], 2);
        assert_eq!(closest(&json!([]), 0.0), None);
    }

    #[test]
    fn a_miss_is_known_for_a_day() {
        let miss = |age: f64| json!({"miss": true, "checked_at": clock::wall() - age, "source": "", "duration": 5.0});
        assert_eq!(from_cache(&miss(60.0)).unwrap().duration, 5.0);
        assert_eq!(from_cache(&miss(90_000.0)), None);
        let hit = json!({"lines": [[1.5, "a"]], "synced": true, "source": "lrclib", "plain": "a", "duration": 9.0});
        assert_eq!(from_cache(&hit).unwrap().lines, [(1.5, "a".to_string())]);
    }

    #[test]
    fn a_payload_says_when_it_is_instrumental() {
        assert_eq!(from_payload(&json!({"instrumental": true, "duration": 3})).source, "lrclib-instrumental");
        assert_eq!(from_payload(&json!({"plainLyrics": "a", "syncedLyrics": null})).source, "lrclib");
    }
}
