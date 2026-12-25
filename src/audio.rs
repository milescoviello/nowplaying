use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::{clock, config, process};

const BUFFER_SECONDS: usize = 20;
const BYTES_PER_SECOND: usize = config::SAMPLE_RATE * 2;
const LEVEL_SAMPLES: usize = 20_000;

pub struct Source {
    pub index: u32,
    pub name: String,
    pub monitor: bool,
}

fn pactl(arguments: &[&str]) -> String {
    process::text("pactl", arguments, Duration::from_secs(5)).unwrap_or_default()
}

pub fn sources() -> Vec<Source> {
    let listing = pactl(&["list", "short", "sources"]);
    let sources = listing.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        let (index, name) = (fields.next()?.parse().ok()?, fields.next()?.to_string());
        Some(Source { index, monitor: name.ends_with(".monitor"), name })
    });
    sources.collect()
}

fn default_device(label: &str) -> Option<String> {
    let info = pactl(&["info"]);
    info.lines().find_map(|line| line.strip_prefix(label)).map(|name| name.trim().to_string())
}

pub fn default_monitor() -> Option<String> {
    default_device("Default Sink:").map(|sink| sink + ".monitor")
}

pub fn default_mic() -> Option<String> {
    let default = default_device("Default Source:").filter(|name| !name.ends_with(".monitor"));
    default.or_else(|| sources().into_iter().find(|source| !source.monitor).map(|source| source.name))
}

pub fn sink_is_busy() -> bool {
    !pactl(&["list", "short", "sink-inputs"]).trim().is_empty()
}

pub fn resolve(preference: &str) -> (Option<String>, &'static str) {
    match preference {
        "loopback" => (default_monitor(), "loopback (forced)"),
        "mic" => (default_mic(), "mic (forced)"),
        "auto" => {
            if let Some(monitor) = sink_is_busy().then(default_monitor).flatten() {
                return (Some(monitor), "loopback (sink is busy)");
            }
            match default_mic() {
                Some(mic) => (Some(mic), "mic (sink idle)"),
                None => (default_monitor(), "loopback (no mic available)"),
            }
        }
        device => (Some(device.to_string()), "explicit source"),
    }
}

pub struct Clip {
    pub samples: Vec<i16>,
    pub end_wall: f64,
}

#[derive(Default)]
struct Heard {
    bytes: Vec<u8>,
    end_wall: f64,
}

pub struct Recording {
    process: Child,
    heard: Arc<Mutex<Heard>>,
}

pub fn parec(source: &str, rate: usize, latency_ms: u32) -> std::io::Result<Child> {
    let mut command = Command::new("parec");
    command.args([format!("--device={source}"), "--format=s16le".to_string(), format!("--rate={rate}")]);
    command.args(["--channels=1".to_string(), format!("--latency-msec={latency_ms}")]);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

pub fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks().0.iter().map(|sample| i16::from_le_bytes(*sample)).collect()
}

pub fn loudness(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let taken = samples.iter().step_by((samples.len() / LEVEL_SAMPLES).max(1));
    let (count, total) = taken.fold((0.0, 0.0), |(count, total), sample| {
        let sample = f64::from(*sample);
        (count + 1.0, total + sample * sample)
    });
    (total / count).sqrt() / 32768.0
}

impl Recording {
    pub fn start(source: &str) -> std::io::Result<Self> {
        let mut process = parec(source, config::SAMPLE_RATE, config::CAPTURE_LATENCY_MS)?;
        let heard = Arc::new(Mutex::new(Heard::default()));
        if let Some(mut output) = process.stdout.take() {
            let heard = Arc::clone(&heard);
            std::thread::spawn(move || {
                let mut chunk = [0; 4096];
                while let Ok(count @ 1..) = output.read(&mut chunk) {
                    let mut heard = heard.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    heard.bytes.extend_from_slice(&chunk[..count]);
                    let extra = heard.bytes.len().saturating_sub(BUFFER_SECONDS * BYTES_PER_SECOND);
                    heard.bytes.drain(..extra / 2 * 2);
                    heard.end_wall = clock::wall();
                }
            });
        }
        Ok(Self { process, heard })
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.process.try_wait(), Ok(None))
    }

    pub fn last(&self, seconds: f64) -> Option<Clip> {
        let wanted = (seconds * config::SAMPLE_RATE as f64) as usize * 2;
        let heard = self.heard();
        let whole = heard.bytes.len() / 2 * 2;
        let start = whole.checked_sub(wanted)?;
        Some(Clip { samples: samples(&heard.bytes[start..whole]), end_wall: heard.end_wall })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loudness_is_a_share_of_full_scale() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[16384, -16384]), 0.5);
        assert!((loudness(&vec![-32768; 60_000]) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_named_device_is_taken_as_it_is() {
        assert_eq!(resolve("alsa_input.usb"), (Some("alsa_input.usb".to_string()), "explicit source"));
    }
}
