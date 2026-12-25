use image::RgbImage;

use super::row::Rgb;

const SIDE: usize = 32;
const HUES: usize = 12;
const COLOURLESS: Rgb = [0xc8, 0xc8, 0xc8];
pub const PLAIN: Rgb = [0xc6, 0x78, 0xdd];

type Colour = [f64; 3];

#[derive(Clone, Copy, Default)]
struct Bucket {
    weight: f64,
    colour: Colour,
}

fn overlap(pixel: usize, start: f64, end: f64) -> f64 {
    (end.min(pixel as f64 + 1.0) - start.max(pixel as f64)).max(0.0)
}

fn averaged(image: &RgbImage) -> Vec<Colour> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let part = |index: usize, whole: usize| {
        let step = whole as f64 / SIDE as f64;
        (index as f64 * step, (index + 1) as f64 * step)
    };
    let mut small = Vec::with_capacity(SIDE * SIDE);
    for (top, bottom) in (0..SIDE).map(|row| part(row, height)) {
        for (left, right) in (0..SIDE).map(|column| part(column, width)) {
            let mut sum = [0.0; 3];
            for y in top as usize..(bottom.ceil() as usize).min(height) {
                for x in left as usize..(right.ceil() as usize).min(width) {
                    let share = overlap(x, left, right) * overlap(y, top, bottom);
                    let pixel = image.get_pixel(x as u32, y as u32).0;
                    sum = std::array::from_fn(|part| sum[part] + share * f64::from(pixel[part]));
                }
            }
            let area = (right - left) * (bottom - top) * 255.0;
            small.push(sum.map(|part| part / area));
        }
    }
    small
}

fn hue([red, green, blue]: Colour, highest: f64, range: f64) -> f64 {
    if range == 0.0 {
        return 0.0;
    }
    let sixths = match highest {
        _ if highest == red => (green - blue) / range,
        _ if highest == green => 2.0 + (blue - red) / range,
        _ => 4.0 + (red - green) / range,
    };
    (sixths / 6.0).rem_euclid(1.0)
}

fn range(colour: Colour) -> (f64, f64) {
    (colour.iter().copied().fold(0.0, f64::max), colour.iter().copied().fold(1.0, f64::min))
}

fn readable(colour: Colour) -> Rgb {
    let (highest, lowest) = range(colour);
    let (spread, light) = (highest - lowest, (highest + lowest) / 2.0);
    let vivid = match light {
        _ if spread == 0.0 => 0.0,
        _ if light <= 0.5 => spread / (highest + lowest),
        _ => spread / (2.0 - highest - lowest),
    };
    let (light, vivid, hue) = (light.clamp(0.6, 0.72), vivid.clamp(0.55, 0.85), hue(colour, highest, spread));
    let high = light + vivid - light * vivid;
    let low = 2.0 * light - high;
    [hue + 1.0 / 3.0, hue, hue - 1.0 / 3.0].map(|hue| {
        let hue = hue.rem_euclid(1.0) * 6.0;
        let part = match hue {
            ..1.0 => low + (high - low) * hue,
            ..3.0 => high,
            ..4.0 => low + (high - low) * (4.0 - hue),
            _ => low,
        };
        (part * 255.0).round_ties_even() as u8
    })
}

fn most_vivid(pixels: &[Colour]) -> Rgb {
    let mut buckets = [Bucket::default(); HUES];
    for pixel in pixels {
        let (highest, lowest) = range(*pixel);
        let vivid = if highest > 0.0 { (highest - lowest) / highest } else { 0.0 };
        if vivid < 0.25 || highest < 0.2 {
            continue;
        }
        let weight = vivid * vivid * highest;
        let bucket = &mut buckets[(hue(*pixel, highest, highest - lowest) * HUES as f64) as usize % HUES];
        bucket.weight += weight;
        bucket.colour = std::array::from_fn(|part| bucket.colour[part] + pixel[part] * weight);
    }
    let around = |index: usize| [(index + HUES - 1) % HUES, index, (index + 1) % HUES].map(|index| buckets[index]);
    let score = |index: usize| {
        let [before, here, after] = around(index).map(|bucket| bucket.weight);
        here + (before + after) / 2.0
    };
    let best = (0..HUES).rev().max_by(|one, other| score(*one).total_cmp(&score(*other))).unwrap_or(0);
    let weight: f64 = around(best).iter().map(|bucket| bucket.weight).sum();
    if weight < 0.01 * (SIDE * SIDE) as f64 {
        return COLOURLESS;
    }
    readable(std::array::from_fn(|part| around(best).iter().map(|bucket| bucket.colour[part]).sum::<f64>() / weight))
}

pub fn of_cover(path: &str) -> Rgb {
    let bytes = std::fs::read(path).ok();
    let image = bytes.and_then(|bytes| image::load_from_memory(&bytes).ok());
    image.map_or(PLAIN, |image| most_vivid(&averaged(&image.to_rgb8())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_vivid_part_decides() {
        let image = RgbImage::from_fn(100, 100, |x, _| image::Rgb(if x < 15 { [230, 20, 30] } else { [90, 95, 100] }));
        let [red, green, blue] = most_vivid(&averaged(&image));
        assert!(red > 200 && green < 140 && blue < 140);
    }

    #[test]
    fn a_grey_cover_is_not_given_a_hue() {
        let image = RgbImage::from_pixel(10, 10, image::Rgb([120, 120, 120]));
        assert_eq!(most_vivid(&averaged(&image)), COLOURLESS);
        assert_eq!(of_cover("/nowhere.jpg"), PLAIN);
    }
}
