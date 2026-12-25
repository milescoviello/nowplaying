use std::fs::File;
use std::io::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config;

static LOG: OnceLock<Option<File>> = OnceLock::new();
static VERBOSE: AtomicBool = AtomicBool::new(false);

pub fn wall() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64())
}

pub fn open_log(verbose: bool) {
    VERBOSE.store(verbose, Ordering::Relaxed);
    LOG.get_or_init(|| File::options().create(true).append(true).open(config::log_path()).ok());
}

fn write(level: &str, text: &str) {
    let line = format!("{} {level} {text}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f"));
    let _ = std::io::stderr().write_all(line.as_bytes());
    if let Some(mut file) = LOG.get().and_then(Option::as_ref) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn info(text: impl AsRef<str>) {
    write("INFO", text.as_ref());
}

pub fn warning(text: impl AsRef<str>) {
    write("WARNING", text.as_ref());
}

pub fn debug(text: impl AsRef<str>) {
    if VERBOSE.load(Ordering::Relaxed) {
        write("DEBUG", text.as_ref());
    }
}
