use std::io::Read;
use std::process::Child;
use std::sync::{Arc, Mutex, MutexGuard};

use realfft::{RealFftPlanner, RealToComplex};

use crate::audio;

pub const FPS: u32 = 60;

const RATE: usize = 44_100;
const WINDOW: usize = 2048;
const LATENCY_MS: u32 = 20;
const SMOOTHING: f64 = 0.5;
const RANGE: f64 = 48.0;
const FLOOR: f64 = -35.0;
const PEAK_FALL: f64 = 0.08;
const KICK: f64 = 0.04;
const GRAVITY: f64 = 0.004;
// The loudest bar's level is 1 give or take the last digit.
const TOP: f64 = 1.0 - 1e-9;
const LOWEST: f64 = 40.0;
const HIGHEST: f64 = 16_000.0;
const BLACKMAN_MEAN: f64 = 0.42;

#[derive(Default)]
pub struct Listener {
    process: Option<Child>,
    heard: Arc<Mutex<Vec<u8>>>,
}

fn held(heard: &Mutex<Vec<u8>>) -> MutexGuard<'_, Vec<u8>> {
    heard.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Listener {
    pub fn start(&mut self) -> Result<(), &'static str> {
        let source = audio::default_monitor().ok_or("no speaker output to listen to")?;
        let mut process = audio::parec(&source, RATE, LATENCY_MS).map_err(|_| "the visualizer needs parec")?;
        self.heard = Arc::default();
        if let Some(mut output) = process.stdout.take() {
            let heard = Arc::clone(&self.heard);
            std::thread::spawn(move || {
                let mut chunk = [0; 4096];
                while let Ok(count @ 1..) = output.read(&mut chunk) {
                    let mut heard = held(&heard);
                    heard.extend_from_slice(&chunk[..count]);
                    let extra = heard.len().saturating_sub(WINDOW * 2) / 2 * 2;
                    heard.drain(..extra);
                }
            });
        }
        self.process = Some(process);
        Ok(())
    }

    pub fn started(&self) -> bool {
        self.process.is_some()
    }

    pub fn died(&mut self) -> bool {
        self.process.as_mut().is_some_and(|process| !matches!(process.try_wait(), Ok(None)))
    }

    pub fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
        held(&self.heard).clear();
    }

    pub fn latest(&self) -> Option<Vec<i16>> {
        let samples = audio::samples(&held(&self.heard));
        (samples.len() >= WINDOW).then_some(samples)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bar {
    pub level: f64,
    pub cap: f64,
    lift: f64,
}

pub struct Spectrum {
    transform: Arc<dyn RealToComplex<f64>>,
    window: Vec<f64>,
    smooth: Vec<f64>,
    peak: f64,
    bars: Vec<Bar>,
}

impl Bar {
    fn follow(&mut self, level: f64) {
        let pushed = level >= self.cap;
        let speed = (level - self.level).clamp(0.0, KICK);
        self.lift = if pushed { self.lift.max(speed) } else { self.lift - GRAVITY };
        let cap = if pushed { level } else { self.cap + self.lift };
        if !pushed && cap <= level {
            self.lift = 0.0;
        }
        self.cap = cap.max(level).clamp(0.0, 1.0);
        if self.cap >= TOP {
            self.lift = self.lift.min(0.0);
        }
        self.level = level;
    }
}

fn hertz(bin: usize) -> f64 {
    bin as f64 * RATE as f64 / WINDOW as f64
}

fn edge(index: usize, bars: usize) -> f64 {
    LOWEST * (HIGHEST / LOWEST).powf(index as f64 / bars as f64)
}

impl Spectrum {
    pub fn new() -> Self {
        let turn = |index: usize| std::f64::consts::TAU * index as f64 / (WINDOW - 1) as f64;
        let blackman = |index| BLACKMAN_MEAN - 0.5 * f64::cos(turn(index)) + 0.08 * f64::cos(2.0 * turn(index));
        Self {
            transform: RealFftPlanner::new().plan_fft_forward(WINDOW),
            window: (0..WINDOW).map(blackman).collect(),
            smooth: vec![0.0; WINDOW / 2 + 1],
            peak: FLOOR,
            bars: Vec::new(),
        }
    }

    fn look(&mut self, samples: &[i16]) {
        let weighted = samples.iter().zip(&self.window).map(|(sample, weight)| f64::from(*sample) / 32768.0 * weight);
        let mut input: Vec<f64> = weighted.collect();
        let mut output = self.transform.make_output_vec();
        self.transform.process(&mut input, &mut output).expect("the lengths match");
        for (smooth, value) in self.smooth.iter_mut().zip(&output) {
            let loudness = value.norm() / (WINDOW as f64 * BLACKMAN_MEAN / 2.0);
            *smooth = SMOOTHING * *smooth + (1.0 - SMOOTHING) * loudness;
        }
    }

    fn between_bins(&self, at: f64) -> f64 {
        let place = at / hertz(1);
        let bin = (place as usize).min(self.smooth.len() - 2);
        self.smooth[bin] + (self.smooth[bin + 1] - self.smooth[bin]) * (place - bin as f64)
    }

    fn decibels(&self, bar: usize, bars: usize) -> f64 {
        let (low, high) = (edge(bar, bars), edge(bar + 1, bars));
        let centre = (low * high).sqrt();
        let bins = (low / hertz(1)).ceil() as usize..((high / hertz(1)).ceil() as usize).min(self.smooth.len());
        let loudest = self.smooth[bins].iter().copied().fold(self.between_bins(centre), f64::max);
        20.0 * (loudest + 1e-9).log10() + 3.0 * (centre / 1000.0).log2()
    }

    pub fn bars(&mut self, samples: &[i16], bars: usize) -> &[Bar] {
        self.look(samples);
        let decibels: Vec<f64> = (0..bars).map(|bar| self.decibels(bar, bars)).collect();
        let loudest = decibels.iter().copied().fold(FLOOR, f64::max);
        self.peak = loudest.max(self.peak - PEAK_FALL);
        let floor = self.peak - RANGE;
        let levels = decibels.into_iter().map(|decibels| ((decibels - floor) / RANGE).clamp(0.0, 1.0));
        if self.bars.len() == bars {
            self.bars.iter_mut().zip(levels).for_each(|(bar, level)| bar.follow(level));
        } else {
            self.bars = levels.map(|level| Bar { level, cap: level, lift: 0.0 }).collect();
        }
        &self.bars
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f64, loudness: f64) -> Vec<i16> {
        let wave = |index| f64::sin(std::f64::consts::TAU * hertz * f64::from(index) / RATE as f64);
        (0..WINDOW as i32).map(|index| (wave(index) * loudness * 32767.0) as i16).collect()
    }

    #[test]
    fn a_tone_stands_in_its_own_band() {
        let mut spectrum = Spectrum::new();
        let bars = spectrum.bars(&tone(1000.0, 0.5), 24).to_vec();
        let tallest = (0..24).max_by(|one, other| bars[*one].level.total_cmp(&bars[*other].level)).unwrap();
        assert!(edge(tallest, 24) <= 1000.0 && edge(tallest + 1, 24) >= 1000.0);
        assert_eq!(bars[tallest].level, 1.0);
    }

    #[test]
    fn silence_stays_on_the_floor() {
        let mut spectrum = Spectrum::new();
        assert!(spectrum.bars(&[0; WINDOW], 16).iter().all(|bar| bar.level == 0.0 && bar.cap == 0.0));
    }

    #[test]
    fn a_cap_is_thrown_up_and_falls_back() {
        let mut bar = Bar::default();
        bar.follow(0.5);
        bar.follow(0.1);
        assert!(bar.cap > 0.5);
        for _ in 0..200 {
            bar.follow(0.1);
        }
        assert_eq!((bar.cap, bar.lift), (0.1, 0.0));
        bar.follow(1.0 - f64::EPSILON);
        assert_eq!(bar.lift, 0.0);
    }
}
