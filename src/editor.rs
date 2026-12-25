use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::files::{read_text, write_whole};
use crate::lyrics::{format_lrc, parse_own};
use crate::state::State;

pub type Tags = Vec<(&'static str, String)>;

pub fn target(state: &State) -> Result<PathBuf, String> {
    let looked_up = !(state.lyrics.is_empty() && state.lyrics_plain.is_empty() && state.lyrics_source.is_empty());
    match (state.title.is_empty(), state.lyrics_file.is_empty(), looked_up) {
        (true, ..) => Err("nothing is playing".to_string()),
        (_, false, _) => Ok(PathBuf::from(&state.lyrics_file)),
        (_, _, true) => Err("this daemon can't keep lyrics of your own; restart it".to_string()),
        _ => Err("still looking up the lyrics".to_string()),
    }
}

pub fn tags(state: &State) -> Tags {
    let mut tags = vec![("ar", state.artist.clone()), ("ti", state.title.clone()), ("al", state.album.clone())];
    if state.duration > 0.0 {
        let seconds = state.duration.round_ties_even() as u64;
        tags.push(("length", format!("{}:{:02}", seconds / 60, seconds % 60)));
    }
    tags
}

fn sheet(state: &State) -> String {
    if !state.lyrics.is_empty() {
        return format_lrc(state.written_lines(), &tags(state));
    }
    let plain = state.written_plain();
    format_lrc(&[], &tags(state)) + "\n" + plain + if plain.is_empty() { "" } else { "\n" }
}

pub fn found_in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|folder| folder.join(program).is_file()))
}

fn editor() -> Result<Vec<String>, String> {
    let set = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    if let Some((name, value)) = ["VISUAL", "EDITOR"].iter().find_map(|name| Some((name, set(name)?))) {
        return shlex::split(&value).ok_or_else(|| format!("can't read ${name}: a quote is left open"));
    }
    let known = ["nano", "vi"].into_iter().find(|program| found_in_path(program));
    known.map(|program| vec![program.to_string()]).ok_or_else(|| "no editor to open: set $EDITOR".to_string())
}

fn saved(path: &Path, text: &str) -> Result<String, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    write_whole(path, text).map_err(|error| format!("couldn't save {name}: {error}"))?;
    Ok(format!("saved {name}"))
}

fn edited(command: &[String], text: &str) -> Result<String, String> {
    let failed = |error: io::Error| format!("couldn't edit the lyrics: {error}");
    let mut file = tempfile::Builder::new().prefix("nowplaying-").suffix(".lrc").tempfile().map_err(failed)?;
    file.write_all(text.as_bytes()).map_err(failed)?;
    let [program, arguments @ ..] = command else { return Err("no editor to open: set $EDITOR".to_string()) };
    let status = Command::new(program).args(arguments).arg(file.path()).status();
    if !status.map_err(|error| format!("couldn't start {program}: {error}"))?.success() {
        return Err("the editor quit with an error; nothing saved".to_string());
    }
    read_text(file.path()).map_err(failed)
}

pub fn edit(state: &State) -> Result<String, String> {
    let path = target(state)?;
    let before = match read_text(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => sheet(state),
        Err(error) => return Err(format!("couldn't read {}: {error}", path.display())),
    };
    let after = edited(&editor()?, &before)?;
    if after == before {
        return Ok("unchanged; nothing saved".to_string());
    }
    if !parse_own(&after).available() {
        return Ok("no lyrics in it; nothing saved".to_string());
    }
    saved(&path, &after)
}

pub fn import(state: &State, source: &Path, force: bool) -> Result<String, String> {
    let path = target(state)?;
    let bytes = std::fs::read(source).map_err(|error| format!("couldn't read {}: {error}", source.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("couldn't read {}: not text", source.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if !parse_own(text).available() {
        return Err(format!("no lyrics in {}", source.display()));
    }
    if path.exists() && !force {
        return Err(format!("there are lyrics saved already, in {}; --force replaces them", path.display()));
    }
    saved(&path, text)
}

pub fn save_beside(path: &Path, text: &str) -> Result<String, String> {
    let is_lrc = path.extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("lrc"));
    saved(&if is_lrc { path.to_path_buf() } else { path.with_extension("lrc") }, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(folder: &Path) -> State {
        State {
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            duration: 62.0,
            lyrics: vec![(1.5, "Privet".to_string())],
            lyrics_original: vec![(1.5, "Привет".to_string())],
            lyrics_file: folder.join("Artist - Song.lrc").to_string_lossy().into_owned(),
            ..State::default()
        }
    }

    #[test]
    fn the_sheet_is_in_the_original_script() {
        let state = playing(Path::new("/x"));
        assert_eq!(sheet(&state), "[ar:Artist]\n[ti:Song]\n[length:1:02]\n[00:01.50]Привет\n");
        let bare = State { title: "Song".to_string(), ..State::default() };
        assert_eq!(sheet(&bare), "[ti:Song]\n\n");
    }

    #[test]
    fn an_edit_is_saved_only_when_something_changed() {
        let folder = tempfile::tempdir().unwrap();
        let state = playing(folder.path());
        let unchanged = edited(&["true".to_string()], &sheet(&state)).unwrap();
        assert_eq!(unchanged, sheet(&state));
        let script = ["sh", "-c", "echo '[00:09.00]more' >> \"$0\""].map(str::to_string);
        assert!(edited(&script, "[00:01.00]a\n").unwrap().ends_with("[00:09.00]more\n"));
        assert!(edited(&["false".to_string()], "").unwrap_err().contains("nothing saved"));
    }

    #[test]
    fn an_import_never_replaces_lyrics_unasked() {
        let folder = tempfile::tempdir().unwrap();
        let (state, source) = (playing(folder.path()), folder.path().join("in.txt"));
        std::fs::write(&source, "words").unwrap();
        assert_eq!(import(&state, &source, false).unwrap(), "saved Artist - Song.lrc");
        assert!(import(&state, &source, false).unwrap_err().contains("--force"));
        assert!(import(&state, &source, true).is_ok());
        std::fs::write(&source, [0xff, 0xfe]).unwrap();
        assert!(import(&state, &source, true).unwrap_err().ends_with("not text"));
    }

    #[test]
    fn a_sync_goes_beside_a_text_file() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(save_beside(&folder.path().join("a.txt"), "x").unwrap(), "saved a.lrc");
        assert_eq!(save_beside(&folder.path().join("b.LRC"), "x").unwrap(), "saved b.LRC");
    }
}
