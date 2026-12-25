use serde_json::{Value, json};
use uuid::Uuid;

use crate::audio::Clip;
use crate::{clock, config, fingerprint, http};

const URL: &str = "https://amp.shazam.com/discovery/v5/en-US/GB/iphone/-/tag";
const OPTIONS: &str = "sync=true&webv3=true&sampling=true&connected=&shazamapiversion=v3&sharehub=true\
    &hubv5minorversion=v5.1&hidelb=true&video=v3";
const HEADERS: [(&str, &str); 5] = [
    ("X-Shazam-Platform", "IPHONE"),
    ("X-Shazam-AppVersion", "14.1.0"),
    ("Accept", "*/*"),
    ("Accept-Language", "en-US"),
    ("User-Agent", "Dalvik/2.1.0 (Linux; U; Android 6.0.1; SM-G920F Build/MMB29K)"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: String,
    pub position_at_clip_end: Option<f64>,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

fn album(track: &Value) -> String {
    let sections = track["sections"].as_array();
    let song = sections.and_then(|sections| sections.iter().find(|section| section["type"] == "SONG"));
    let facts = song.and_then(|song| song["metadata"].as_array());
    let album = facts.and_then(|facts| facts.iter().find(|fact| fact["title"] == "Album"));
    album.map_or_else(String::new, |album| text(&album["text"]))
}

// Shazam's offset is where the fingerprinted window starts in the track. That window is the middle
// of the clip, and the samples arrived one capture latency after they were played.
fn position(offset: f64) -> f64 {
    offset + (config::CLIP_SECONDS + config::SEGMENT_SECONDS) / 2.0 + f64::from(config::CAPTURE_LATENCY_MS) / 1000.0
}

fn read(answer: &Value) -> Option<Match> {
    let track = answer.get("track").filter(|track| track.as_object().is_some_and(|track| !track.is_empty()))?;
    let images = &track["images"];
    let cover = [&images["coverarthq"], &images["coverart"]].map(text).into_iter().find(|url| !url.is_empty());
    let title = text(&track["title"]);
    Some(Match {
        key: track["key"].as_str().filter(|key| !key.is_empty()).unwrap_or(&title).to_string(),
        artist: text(&track["subtitle"]),
        album: album(track),
        cover: cover.unwrap_or_default(),
        position_at_clip_end: answer["matches"][0]["offset"].as_f64().map(position),
        title,
    })
}

pub fn recognize(clip: &Clip) -> Result<Option<Match>, ureq::Error> {
    let window = (config::SEGMENT_SECONDS * config::SAMPLE_RATE as f64) as usize;
    let start = clip.samples.len().saturating_sub(window) / 2;
    let samples = &clip.samples[start..clip.samples.len().min(start + window)];
    let milliseconds = samples.len() * 1000 / config::SAMPLE_RATE;
    let body = json!({
        "timezone": "Europe/Moscow",
        "signature": {"uri": fingerprint::uri(samples), "samplems": milliseconds},
        "timestamp": (clock::wall() * 1000.0) as u64,
        "context": {},
        "geolocation": {},
    });
    let [first, second] = [(); 2].map(|()| Uuid::new_v4().to_string().to_uppercase());
    http::post(&format!("{URL}/{first}/{second}?{OPTIONS}"), &HEADERS, &body).map(|answer| read(&answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_names_the_track_and_the_place() {
        let answer = json!({"matches": [{"offset": 30.5}], "track": {
            "key": "123", "title": "Song", "subtitle": "Artist", "images": {"coverart": "https://c"},
            "sections": [{"type": "SONG", "metadata": [{"title": "Album", "text": "Disc"}]}],
        }});
        let found = read(&answer).unwrap();
        assert_eq!((found.key.as_str(), found.album.as_str(), found.cover.as_str()), ("123", "Disc", "https://c"));
        assert!((found.position_at_clip_end.unwrap() - 41.55).abs() < 1e-9);
        assert_eq!(read(&json!({"matches": []})), None);
    }
}
