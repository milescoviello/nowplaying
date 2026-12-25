use std::sync::Arc;

use super::core::Track;
use super::{Daemon, blocking, covers, held, replace};
use crate::lrclib::{self, Wanted};
use crate::lyrics::Lyrics;
use crate::mpris::{self, Now};
use crate::own::{self, OwnFile};
use crate::state::State;
use crate::translit::{self, Latin};
use crate::{clock, enrich};

struct Found {
    lyrics: Lyrics,
    latin: Option<Latin>,
    own: OwnFile,
}

fn find(track: &Track, duration: f64) -> Found {
    let own = own::find(&track.artist, &track.title);
    let wanted = Wanted { artist: &track.artist, title: &track.title, album: &track.album, duration };
    let lyrics = own::load(&own).unwrap_or_else(|| lrclib::fetch(&wanted));
    let latin = translit::lyrics(&lyrics.lines, &lyrics.plain);
    Found { lyrics, latin, own }
}

fn explanation(lyrics: &Lyrics) -> &'static str {
    match (lyrics.source.ends_with("-instrumental"), lyrics.available(), lyrics.synced) {
        (true, ..) => "instrumental",
        (_, false, _) => "no lyrics found on LRCLIB",
        (_, _, false) => "unsynced lyrics only",
        _ => "",
    }
}

fn show(state: &mut State, found: Found) {
    let Found { lyrics, latin, own } = found;
    state.message = explanation(&lyrics).to_string();
    state.lyrics_synced = lyrics.synced;
    state.lyrics_file = own.path.to_string_lossy().into_owned();
    state.lyrics_original = Vec::new();
    state.lyrics_plain_original = String::new();
    if lyrics.duration > 0.0 {
        state.duration = lyrics.duration;
    }
    state.lyrics_source = lyrics.source;
    match latin {
        None => (state.lyrics, state.lyrics_plain) = (lyrics.lines, lyrics.plain),
        Some(latin) => {
            (state.lyrics, state.lyrics_plain) = (latin.lines, latin.plain);
            (state.lyrics_original, state.lyrics_plain_original) = (lyrics.lines, lyrics.plain);
        }
    }
}

fn names(artist: &str, title: &str) -> String {
    format!("{} - {title}", if artist.is_empty() { "?" } else { artist })
}

impl Daemon {
    pub async fn load_cover(&self, url: &str) {
        let (key, url) = (self.key(), url.to_string());
        let path = blocking(move || covers::download(&url)).await.ok().flatten().unwrap_or_default();
        let mut core = self.core();
        if core.state.key == key {
            core.state.cover_file = path;
        }
    }

    pub async fn load_lyrics(&self, track: Track) {
        let (key, duration) = (self.key(), self.core().state.duration);
        let wanted = track.clone();
        let found = match blocking(move || find(&wanted, duration)).await {
            Ok(found) => found,
            Err(error) => return clock::warning(format!("loading lyrics failed: {error}")),
        };
        let mut core = self.core();
        if core.state.key == key {
            core.own = Some((track, found.own.clone()));
            show(&mut core.state, found);
        }
    }

    pub fn start_loading(self: &Arc<Self>, now: &Now) {
        clock::info(format!("mpris track: {}", names(&now.artist, &now.title)));
        let task = tokio::spawn(Arc::clone(self).load_track(now.clone()));
        replace(&self.loading, Some(task.abort_handle()));
        replace(&self.reloading, None);
    }

    async fn enrich(&self, now: &Now) -> String {
        let (artist, title) = (now.artist.clone(), now.title.clone());
        let info = blocking(move || enrich::lookup(&artist, &title)).await.ok().flatten();
        let mut core = self.core();
        let state = &mut core.state;
        let Some(info) = info.filter(|info| info.usable() && state.key == format!("mpris:{}", now.key())) else {
            return now.art_url.clone();
        };
        for (shown, better) in
            [(&mut state.artist, &info.artist), (&mut state.album, &info.album), (&mut state.title, &info.title)]
        {
            if !better.is_empty() {
                shown.clone_from(better);
            }
        }
        if info.duration > 0.0 && now.duration == 0.0 {
            state.duration = info.duration;
        }
        state.source_label = format!("player metadata + {}", info.source);
        clock::info(format!("enriched via {}: {} - {} [{}]", info.source, state.artist, state.title, state.album));
        if info.art_url.is_empty() { now.art_url.clone() } else { info.art_url }
    }

    async fn load_track(self: Arc<Self>, now: Now) {
        let key = self.key();
        let art_url = self.enrich(&now).await;
        if art_url.starts_with("http://") || art_url.starts_with("https://") {
            self.load_cover(&art_url).await;
        } else if let Some(path) = art_url.strip_prefix("file://") {
            self.core().state.cover_file = path.to_string();
        }
        self.broadcast();
        // Library titles carry endings like "(remastered 2024)" that LRCLIB only matches unsynced.
        let track = {
            let state = &self.core().state;
            let title = mpris::clean_title(&state.title);
            Track { key: key.clone(), artist: state.artist.clone(), title, album: state.album.clone() }
        };
        self.load_lyrics(track).await;
        self.broadcast();
    }

    async fn reload(self: Arc<Self>, track: Track) {
        self.load_lyrics(track).await;
        self.broadcast();
    }

    pub fn check_own_lyrics(self: &Arc<Self>) {
        if held(&self.reloading).as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let core = self.core();
        let Some((track, seen)) = core.own.clone().filter(|(track, _)| track.key == core.state.key) else { return };
        drop(core);
        if own::find(&track.artist, &track.title) != seen {
            clock::info(format!("own lyrics changed for {}", names(&track.artist, &track.title)));
            let task = tokio::spawn(Arc::clone(self).reload(track));
            replace(&self.reloading, Some(task.abort_handle()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transliterated_lyrics_keep_their_own_script_beside_them() {
        let lyrics = Lyrics {
            lines: vec![(1.0, "Привет".to_string())],
            synced: true,
            source: "lrclib".to_string(),
            plain: "Привет".to_string(),
            duration: 9.0,
        };
        let latin = translit::lyrics(&lyrics.lines, &lyrics.plain);
        let mut state = State::default();
        show(&mut state, Found { lyrics, latin, own: own::find("A", "B") });
        assert_eq!((state.lyrics[0].1.as_str(), state.lyrics_original[0].1.as_str()), ("Privet", "Привет"));
        assert_eq!((state.lyrics_plain.as_str(), state.lyrics_plain_original.as_str()), ("Privet", "Привет"));
        assert_eq!((state.duration, state.message.as_str()), (9.0, ""));
    }

    #[test]
    fn missing_lyrics_are_explained() {
        let lyrics =
            |source: &str, plain: &str| Lyrics { source: source.into(), plain: plain.into(), ..Lyrics::default() };
        assert_eq!(explanation(&lyrics("lrclib-instrumental", "")), "instrumental");
        assert_eq!(explanation(&lyrics("", "")), "no lyrics found on LRCLIB");
        assert_eq!(explanation(&lyrics("own", "words")), "unsynced lyrics only");
    }
}
