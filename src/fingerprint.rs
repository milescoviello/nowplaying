use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use realfft::RealFftPlanner;

use crate::config;

const WINDOW: usize = 2048;
const HOP: usize = 128;
const BINS: usize = WINDOW / 2 + 1;
const RING: usize = 256;
const PEAK_DELAY: usize = 46;
const SPREAD_DELAY: usize = 49;
const QUIETEST_PEAK: f32 = 1.0 / 64.0;
const NEARBY_BINS: [isize; 8] = [-10, -7, -4, -3, 1, 2, 5, 8];
const NEARBY_PASSES: [isize; 14] = [-53, -45, 165, 172, 179, 186, 193, 200, 214, 221, 228, 235, 242, 249];
const BAND_EDGES: [f32; 5] = [250.0, 520.0, 1450.0, 3500.0, 5500.0];
const URI: &str = "data:audio/vnd.shazam.sig;base64,";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Peak {
    pass: u32,
    magnitude: u16,
    bin: u16,
}

struct Passes {
    written: usize,
    rows: Vec<[f32; BINS]>,
}

impl Passes {
    fn new() -> Self {
        Self { written: 0, rows: vec![[0.0; BINS]; RING] }
    }

    fn index(&self, offset: isize) -> usize {
        (self.written as isize + offset).rem_euclid(RING as isize) as usize
    }

    fn at(&self, offset: isize) -> &[f32; BINS] {
        &self.rows[self.index(offset)]
    }

    fn push(&mut self, row: [f32; BINS]) {
        let index = self.index(0);
        self.rows[index] = row;
        self.written += 1;
    }
}

fn spread(spreads: &mut Passes, power: &[f32; BINS]) {
    let mut row = *power;
    for bin in 0..BINS - 2 {
        row[bin] = power[bin].max(power[bin + 1]).max(power[bin + 2]);
    }
    for back in [-1, -3, -6] {
        let index = spreads.index(back);
        for (earlier, now) in spreads.rows[index].iter_mut().zip(&row) {
            *earlier = earlier.max(*now);
        }
    }
    spreads.push(row);
}

fn is_peak(powers: &Passes, spreads: &Passes, bin: usize) -> bool {
    let (power, around) = (powers.at(-(PEAK_DELAY as isize))[bin], spreads.at(-(SPREAD_DELAY as isize)));
    if power < QUIETEST_PEAK || power < around[bin - 1] {
        return false;
    }
    let beside = NEARBY_BINS.iter().map(|offset| around[(bin as isize + offset) as usize]);
    let before_and_after = NEARBY_PASSES.iter().map(|offset| spreads.at(*offset)[bin - 1]);
    beside.chain(before_and_after).all(|other| power > other)
}

fn magnitude(power: f32) -> f32 {
    power.max(QUIETEST_PEAK).ln() * 1477.3 + 6144.0
}

fn measured(powers: &Passes, spreads: &Passes, bin: usize) -> Option<(usize, Peak)> {
    let row = powers.at(-(PEAK_DELAY as isize));
    let [before, here, after] = [bin - 1, bin, bin + 1].map(|bin| magnitude(row[bin]));
    let shift = (after - before) * 32.0 / (here * 2.0 - before - after);
    let fine_bin = (bin * 64) as i32 + shift as i32;
    let hertz = fine_bin as f32 * (config::SAMPLE_RATE as f32 / WINDOW as f32 / 64.0);
    let band = BAND_EDGES.iter().rposition(|edge| hertz >= *edge)?;
    let band = if hertz == BAND_EDGES[4] { 3 } else { band };
    let pass = (spreads.written - PEAK_DELAY) as u32;
    (band < 4).then_some((band, Peak { pass, magnitude: here as u16, bin: fine_bin as u16 }))
}

fn peaks(samples: &[i16]) -> [Vec<Peak>; 4] {
    let window: Vec<f32> = (1..=WINDOW)
        .map(|index| 0.5 - 0.5 * (std::f64::consts::TAU * index as f64 / (WINDOW + 1) as f64).cos() as f32)
        .collect();
    let transform = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let (mut input, mut output) = (transform.make_input_vec(), transform.make_output_vec());
    let mut recent = [0_i16; WINDOW];
    let (mut powers, mut spreads) = (Passes::new(), Passes::new());
    let mut bands = [const { Vec::new() }; 4];
    for hop in samples.as_chunks::<HOP>().0 {
        recent.copy_within(HOP.., 0);
        recent[WINDOW - HOP..].copy_from_slice(hop);
        for ((slot, sample), weight) in input.iter_mut().zip(&recent).zip(&window) {
            *slot = f32::from(*sample) * weight;
        }
        transform.process(&mut input, &mut output).expect("the lengths match");
        let power = std::array::from_fn(|bin| (output[bin].norm_sqr() / (1 << 17) as f32).max(1e-10));
        powers.push(power);
        spread(&mut spreads, &power);
        if spreads.written >= PEAK_DELAY {
            let found = (10..1015).filter(|bin| is_peak(&powers, &spreads, *bin));
            for (band, peak) in found.filter_map(|bin| measured(&powers, &spreads, bin)) {
                bands[band].push(peak);
            }
        }
    }
    bands
}

fn band_bytes(peaks: &[Peak]) -> Vec<u8> {
    let (mut bytes, mut pass) = (Vec::new(), 0);
    for peak in peaks {
        if peak.pass - pass >= 255 {
            bytes.push(255);
            bytes.extend(peak.pass.to_le_bytes());
            pass = peak.pass;
        }
        bytes.push((peak.pass - pass) as u8);
        bytes.extend(peak.magnitude.to_le_bytes());
        bytes.extend(peak.bin.to_le_bytes());
        pass = peak.pass;
    }
    bytes
}

fn message(bands: &[Vec<Peak>; 4], samples: usize) -> Vec<u8> {
    let mut contents = Vec::new();
    for (band, peaks) in (0_u32..).zip(bands).filter(|(_, peaks)| !peaks.is_empty()) {
        let bytes = band_bytes(peaks);
        contents.extend((0x6003_0040 + band).to_le_bytes());
        contents.extend((bytes.len() as u32).to_le_bytes());
        contents.extend(&bytes);
        contents.resize(contents.len().next_multiple_of(4), 0);
    }
    let size = contents.len() as u32 + 8;
    let samples = (samples as f64 + config::SAMPLE_RATE as f64 * 0.24) as u32;
    let header = [size, 0x9411_9c00, 0, 0, 0, 3 << 27, 0, 0, samples, (15 << 19) + 0x40000, 0x4000_0000, size];
    let mut checked: Vec<u8> = header.iter().flat_map(|word: &u32| word.to_le_bytes()).collect();
    checked.extend(contents);
    let start = [0xcafe_2580_u32, crc32fast::hash(&checked)];
    start.iter().flat_map(|word| word.to_le_bytes()).chain(checked).collect()
}

pub fn uri(samples: &[i16]) -> String {
    URI.to_string() + &STANDARD.encode(message(&peaks(samples), samples.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound() -> Vec<i16> {
        let sample = |at: i32| {
            let (time, beat) = (f64::from(at), f64::from(at % 8000) / 8000.0);
            let sweep = 9000.0 * f64::sin(time * time * 6e-6);
            let note = 7000.0 * f64::sin(time * 0.2 * f64::from(1 + (at / 8000) % 5)) * (1.0 - beat);
            (sweep + note) as i16
        };
        (0..160_000).map(sample).collect()
    }

    #[test]
    fn the_peaks_are_those_of_shazamio_core() {
        let bands = peaks(&sound());
        assert_eq!([0, 1, 2].map(|band| bands[band].len()), [7, 15, 36]);
        let first = [0, 1, 2].map(|band| (bands[band][0].pass, bands[band][0].magnitude, bands[band][0].bin));
        assert_eq!(first, [(13, 32924, 4173), (75, 32725, 8345), (138, 32651, 12516)]);
    }

    #[test]
    fn a_message_is_padded_and_checked() {
        let peak = |pass| Peak { pass, magnitude: 1, bin: 2 };
        assert_eq!(band_bytes(&[peak(3), peak(300)]), [3, 1, 0, 2, 0, 255, 44, 1, 0, 0, 0, 1, 0, 2, 0]);
        let message = message(&[vec![peak(3)], Vec::new(), Vec::new(), Vec::new()], 160_000);
        assert_eq!(message.len(), 48 + 8 + 8 + 8);
        assert_eq!(message[4..8], crc32fast::hash(&message[8..]).to_le_bytes());
    }
}
