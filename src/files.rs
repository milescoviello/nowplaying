use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub type Changed = (i64, i64, u64, u64);

pub fn changed(path: &Path) -> Option<Changed> {
    let data = std::fs::metadata(path).ok()?;
    Some((data.mtime(), data.mtime_nsec(), data.ino(), data.size()))
}

pub fn read_text(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let partial = path.with_file_name(format!(".{name}.tmp"));
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole_and_read_without_its_mark() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/x.lrc");
        write_whole(&path, "\u{feff}[00:01.00]a").unwrap();
        assert_eq!(read_text(&path).unwrap(), "[00:01.00]a");
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}
