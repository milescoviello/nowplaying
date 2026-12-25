use std::path::PathBuf;
use std::time::Duration;

const APP: &str = "nowplaying";

pub const SAMPLE_RATE: usize = 16_000;
pub const SEGMENT_SECONDS: f64 = 10.0;
pub const CLIP_SECONDS: f64 = 12.0;
pub const CAPTURE_LATENCY_MS: u32 = 50;

pub const SILENCE_RMS: f64 = 0.004;
pub const PROBE_SECONDS: f64 = 1.0;

pub const PAUSE_IDLE_SECONDS: f64 = 15.0;
// Plex reports a position only every 15 s or so, and repeats it in between.
pub const POSITION_RESYNC_TOLERANCE: f64 = 2.5;
// A player's first reading after a seek can be stale (VLC repeats the landing point for about a
// second), and an error under the tolerance above would never be corrected.
pub const SETTLE_SECONDS: f64 = 4.0;
pub const SETTLE_TOLERANCE: f64 = 0.1;

pub const IDLE_POLL: Duration = Duration::from_secs(3);
pub const SEARCH_INTERVAL: Duration = Duration::from_secs(2);
pub const VERIFY_INTERVAL: Duration = Duration::from_secs(15);
pub const RESYNC_TOLERANCE: f64 = 3.0;

pub const SOURCES: [&str; 4] = ["mpris", "auto", "loopback", "mic"];

pub const LYRICS_MISS_TTL: f64 = 24.0 * 3600.0;
pub const COVER_CACHE_BYTES: u64 = 50 * 1024 * 1024;

pub const START_HINT: &str = "start it with: nowplaying daemon --source mpris";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn base(variable: &str, fallback: &str) -> PathBuf {
    let set = std::env::var_os(variable).filter(|value| !value.is_empty());
    set.map_or_else(|| home().join(fallback), PathBuf::from).join(APP)
}

fn runtime(name: &str) -> PathBuf {
    let set = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty());
    let user = rustix::process::getuid().as_raw();
    set.map_or_else(|| PathBuf::from(format!("/tmp/{APP}-{user}")), PathBuf::from).join(name)
}

pub fn socket_path() -> PathBuf {
    runtime("nowplaying.sock")
}

pub fn pid_path() -> PathBuf {
    runtime("nowplaying.pid")
}

pub fn visualizer_path() -> PathBuf {
    runtime("nowplaying.vis")
}

pub fn overlay_page_path() -> PathBuf {
    runtime("nowplaying-overlay.qml")
}

pub fn cache_dir() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache")
}

pub fn state_file() -> PathBuf {
    cache_dir().join("state.json")
}

pub fn log_path() -> PathBuf {
    cache_dir().join("daemon.log")
}

pub fn lyrics_cache_dir() -> PathBuf {
    cache_dir().join("lyrics")
}

pub fn covers_dir() -> PathBuf {
    cache_dir().join("covers")
}

pub fn data_dir() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share")
}

pub fn own_lyrics_dir() -> PathBuf {
    data_dir().join("lyrics")
}

pub fn config_dir() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config")
}

pub fn source_file() -> PathBuf {
    config_dir().join("source")
}

pub fn settings(name: &str) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(config_dir().join(name)).unwrap_or_default();
    let lines = text.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once('='));
    lines.map(|(key, value)| (key.trim().to_string(), value.trim().to_string())).collect()
}
