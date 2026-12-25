use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use caseless::default_case_fold_str;
use unicode_normalization::UnicodeNormalization;

use crate::config;
use crate::files::{Changed, changed, read_text};
use crate::lyrics::{Lyrics, parse_own};
use crate::text::is_word;

const LONGEST_NAME: usize = 240;

#[derive(Clone, Debug, PartialEq)]
pub struct OwnFile {
    pub path: PathBuf,
    changed: Option<Changed>,
}

#[derive(Default)]
struct Index {
    folder: Option<Changed>,
    files: HashMap<String, PathBuf>,
}

static INDEX: Mutex<Option<Index>> = Mutex::new(None);

fn loose(name: &str) -> String {
    let name: String = name.nfkc().collect();
    let name = default_case_fold_str(&name).replace(['\'', '’'], "");
    let words = name.split(|letter| !is_word(letter)).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

fn is_lrc(path: &Path) -> bool {
    path.extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("lrc"))
}

fn is_own(path: &Path) -> bool {
    let hidden = path.file_name().is_none_or(|name| name.to_string_lossy().starts_with('.'));
    !hidden && (is_lrc(path) || path.extension().is_some_and(|suffix| suffix.eq_ignore_ascii_case("txt")))
}

fn read_folder(folder: &Path) -> HashMap<String, PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut files: Vec<_> =
        entries.filter(|path| is_own(path)).map(|path| (is_lrc(&path), changed(&path), path)).collect();
    files.sort();
    let name = |path: &Path| loose(&path.file_stem().unwrap_or_default().to_string_lossy());
    files.into_iter().map(|(_, _, path)| (name(&path), path)).collect()
}

fn existing(name: &str) -> Option<PathBuf> {
    let folder = config::own_lyrics_dir();
    let now = changed(&folder);
    let mut index = INDEX.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if index.as_ref().is_none_or(|index| index.folder != now) {
        *index = Some(Index { folder: now, files: read_folder(&folder) });
    }
    index.as_ref()?.files.get(name).cloned()
}

fn file_name(name: &str) -> String {
    let name = name.replace('/', "-").replace('\0', "");
    let name = name.trim_start_matches('.');
    let mut end = name.len().min(LONGEST_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = name[..end].trim();
    format!("{}.lrc", if name.is_empty() { "untitled" } else { name })
}

pub fn find(artist: &str, title: &str) -> OwnFile {
    let name = if artist.is_empty() { title.to_string() } else { format!("{artist} - {title}") };
    let known = Some(loose(&name)).filter(|loose| !loose.is_empty()).and_then(|loose| existing(&loose));
    let path = known.unwrap_or_else(|| config::own_lyrics_dir().join(file_name(&name)));
    OwnFile { changed: changed(&path), path }
}

pub fn load(file: &OwnFile) -> Option<Lyrics> {
    read_text(&file.path).ok().map(|text| parse_own(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_loosely() {
        assert_eq!(loose("Don't_Stop  (Ｌive) - ß!"), "dont stop live ss");
        assert_eq!(loose("ไทย"), loose("ไทย"));
        assert_eq!(loose("..."), "");
    }

    #[test]
    fn a_new_file_gets_a_safe_name() {
        assert_eq!(file_name("AC/DC - T.N.T."), "AC-DC - T.N.T..lrc");
        assert_eq!(file_name("..."), "untitled.lrc");
        assert_eq!(file_name(&"é".repeat(200)).len(), 240 + 4);
    }

    #[test]
    fn an_lrc_wins_over_a_text_file() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["A - B.txt", "a_b.LRC", ".hidden.lrc", "other.pdf"] {
            std::fs::write(folder.path().join(name), "x").unwrap();
        }
        let files = read_folder(folder.path());
        assert_eq!(files, HashMap::from([("a b".to_string(), folder.path().join("a_b.LRC"))]));
    }
}
