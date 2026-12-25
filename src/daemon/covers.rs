use std::fs::{File, Metadata};
use std::path::PathBuf;
use std::time::SystemTime;

use crate::{clock, config, http, lrclib};

pub fn download(url: &str) -> Option<String> {
    let path = config::covers_dir().join(format!("{}.jpg", lrclib::hash(url)));
    let shown = path.to_string_lossy().into_owned();
    if std::fs::metadata(&path).is_ok_and(|data| data.len() > 0) {
        let _ = File::options().append(true).open(&path).and_then(|file| file.set_modified(SystemTime::now()));
        return Some(shown);
    }
    let failed = |error: String| clock::debug(format!("cover download failed: {error}"));
    let image = http::bytes(url).map_err(|error| failed(error.to_string())).ok()?;
    if image.is_empty() {
        return None;
    }
    let partial = path.with_extension("part");
    let written = std::fs::write(&partial, image).and_then(|()| std::fs::rename(&partial, &path));
    written.map_err(|error| failed(error.to_string())).ok()?;
    prune();
    Some(shown)
}

fn oldest_beyond(mut files: Vec<(PathBuf, Metadata)>, budget: u64) -> Vec<PathBuf> {
    files.sort_by_key(|(_, data)| data.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    let mut total: u64 = files.iter().map(|(_, data)| data.len()).sum();
    let over = files.into_iter().take_while(|(_, data)| {
        let over = total > budget;
        total = total.saturating_sub(data.len());
        over
    });
    over.map(|(path, _)| path).collect()
}

pub fn prune() {
    let entries = std::fs::read_dir(config::covers_dir()).into_iter().flatten().flatten();
    let files = entries.filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)));
    for path in oldest_beyond(files.filter(|(_, data)| data.is_file()).collect(), config::COVER_CACHE_BYTES) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_covers_shown_longest_ago_go_first() {
        let folder = tempfile::tempdir().unwrap();
        let files = [("new", 1), ("old", 300), ("middle", 200)].map(|(name, age)| {
            let path = folder.path().join(name);
            std::fs::write(&path, [0; 100]).unwrap();
            let shown = SystemTime::now() - Duration::from_secs(age);
            File::options().append(true).open(&path).unwrap().set_modified(shown).unwrap();
            let data = std::fs::metadata(&path).unwrap();
            (path, data)
        });
        let names = |budget| {
            let gone = oldest_beyond(files.to_vec(), budget);
            gone.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(300), [""; 0]);
        assert_eq!(names(299), ["old"]);
        assert_eq!(names(100), ["old", "middle"]);
    }
}
