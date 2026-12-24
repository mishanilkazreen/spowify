//! Picks background colours from covers and keeps text on them readable.

use slint::{Color, Rgba8Pixel};

/// The brightness of the background in the dark and light themes, as relative luminance.
const DARK_LUMINANCE: f32 = 0.09;
const LIGHT_LUMINANCE: f32 = 0.55;
/// Limits how strong the colour can be.
const MAX_SATURATION: f32 = 0.55;
/// The brightness of the two gradient colours, as relative luminance.
const DARK_FIRST: f32 = 0.11;
const DARK_SECOND: f32 = 0.06;
const LIGHT_FIRST: f32 = 0.5;
const LIGHT_SECOND: f32 = 0.64;
/// Limits how strong the gradient colours can be.
const MAX_VIVID: f32 = 0.7;
/// How many groups the hues are sorted into.
const HUES: usize = 24;
/// How many groups lie between two colours that look different.
const HUES_APART: usize = 3;
/// How common the second colour must be, compared with the first.
const SECOND_SHARE: f32 = 0.12;
/// Covers with less colour than this count as grey.
const GREY: f32 = 0.03;
/// Every seventh pixel is enough to find the main colour.
const STEP: usize = 7;

/// A background colour for each theme, and two livelier ones for gradients.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverTint {
    pub dark: Color,
    pub light: Color,
    pub dark_pair: [Color; 2],
    pub light_pair: [Color; 2],
}

/// Finds the main colour of a cover.
pub fn from_pixels(pixels: &[Rgba8Pixel]) -> Option<CoverTint> {
    let (mut sums, mut total) = ([0.0_f32; 3], 0.0_f32);
    let mut hues = [([0.0_f32; 3], 0.0_f32); HUES];
    let mut count = 0.0_f32;
    for pixel in pixels.iter().step_by(STEP) {
        let channels = [pixel.r, pixel.g, pixel.b].map(f32::from);
        let most = channels.iter().copied().fold(0.0, f32::max);
        let least = channels.iter().copied().fold(255.0, f32::min);
        // Keeps black borders from deciding the colour.
        let weight = 1.0 + most - least;
        for (sum, channel) in sums.iter_mut().zip(channels) {
            *sum += channel * weight;
        }
        total += weight;
        count += 1.0;

        let strength = (most - least) / 255.0;
        let (hue, _) = hue_and_saturation(channels.map(|channel| channel / 255.0));
        let group = &mut hues[(hue * HUES as f32 / 6.0) as usize % HUES];
        for (sum, channel) in group.0.iter_mut().zip(channels) {
            *sum += channel * strength;
        }
        group.1 += strength;
    }
    if total == 0.0 {
        return None;
    }
    let (hue, saturation) = hue_and_saturation(sums.map(|sum| sum / total / 255.0));
    let coloured: f32 = hues.iter().map(|(_, weight)| weight).sum();
    let [first, second] = if coloured / count < GREY {
        [(hue, saturation.min(MAX_SATURATION)); 2]
    } else {
        main_hues(&hues)
    };
    let pair = |lights: [f32; 2]| {
        [
            with_luminance(first.0, first.1, lights[0]),
            with_luminance(second.0, second.1, lights[1]),
        ]
    };
    let saturation = saturation.min(MAX_SATURATION);
    Some(CoverTint {
        dark: with_luminance(hue, saturation, DARK_LUMINANCE),
        light: with_luminance(hue, saturation, LIGHT_LUMINANCE),
        dark_pair: pair([DARK_FIRST, DARK_SECOND]),
        light_pair: pair([LIGHT_FIRST, LIGHT_SECOND]),
    })
}

/// Returns the hue and saturation of the two main colours. Both are the same if there is only one.
fn main_hues(hues: &[([f32; 3], f32); HUES]) -> [(f32, f32); 2] {
    // Includes both neighbours, because a colour can lie between two groups.
    let around = |at: usize| {
        let mut sum = ([0.0_f32; 3], 0.0_f32);
        for step in [HUES - 1, 0, 1] {
            let (channels, weight) = hues[(at + step) % HUES];
            for (total, channel) in sum.0.iter_mut().zip(channels) {
                *total += channel;
            }
            sum.1 += weight;
        }
        sum
    };
    let strongest = |allowed: &dyn Fn(usize) -> bool| {
        let groups = (0..HUES).filter(|at| allowed(*at));
        groups
            .max_by(|a, b| around(*a).1.total_cmp(&around(*b).1))
            .unwrap_or(0)
    };
    let colour = |at: usize| {
        let (channels, weight) = around(at);
        let (hue, saturation) = hue_and_saturation(channels.map(|sum| sum / weight / 255.0));
        (hue, saturation.min(MAX_VIVID))
    };
    let first = strongest(&|_| true);
    let second = strongest(&|at| {
        let distance = at.abs_diff(first);
        distance.min(HUES - distance) >= HUES_APART
    });
    let is_common = around(second).1 >= around(first).1 * SECOND_SHARE;
    let second = if is_common { second } else { first };
    [colour(first), colour(second)]
}

fn hue_and_saturation([r, g, b]: [f32; 3]) -> (f32, f32) {
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    if range < 0.001 {
        return (0.0, 0.0);
    }
    let sixth = if most == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if most == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    let saturation = range / (1.0 - (most + least - 1.0).abs()).max(0.001);
    (sixth, saturation)
}

/// Converts a colour to RGB, with `hue` from 0 to 6.
fn rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let channel = |offset: f32| {
        let distance = ((hue + offset).rem_euclid(6.0) - 3.0).abs();
        lightness - chroma / 2.0 + chroma * (distance - 1.0).clamp(0.0, 1.0)
    };
    [channel(0.0), channel(4.0), channel(2.0)]
}

fn luminance(channels: [f32; 3]) -> f32 {
    let [r, g, b] = channels.map(|channel| {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn with_luminance(hue: f32, saturation: f32, target: f32) -> Color {
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = (low + high) / 2.0;
        if luminance(rgb(hue, saturation, middle)) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    let [r, g, b] = rgb(hue, saturation, low);
    Color::from_rgb_f32(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tint(r: u8, g: u8, b: u8) -> CoverTint {
        from_pixels(&[Rgba8Pixel::new(r, g, b, 255); 50]).expect("a colour")
    }

    fn contrast(a: Color, b: [u8; 3]) -> f32 {
        let light = |channels: [u8; 3]| luminance(channels.map(|c| f32::from(c) / 255.0)) + 0.05;
        let (a, b) = (light([a.red(), a.green(), a.blue()]), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_stays_readable_on_any_cover() {
        let samples = [0, 90, 170, 255];
        for r in samples {
            for g in samples {
                for b in samples {
                    let tint = tint(r, g, b);
                    // These are the text colours from `theme.slint`.
                    assert!(contrast(tint.dark, [0xf1, 0xf3, 0xf5]) > 4.5, "{r} {g} {b}");
                    assert!(
                        contrast(tint.light, [0x1a, 0x1d, 0x21]) > 4.5,
                        "{r} {g} {b}"
                    );
                }
            }
        }
    }

    /// Mixes two colours as Slint draws text that isn't fully opaque.
    fn mixed(over: [u8; 3], share: f32, under: Color) -> [u8; 3] {
        let under = [under.red(), under.green(), under.blue()];
        std::array::from_fn(|i| {
            (f32::from(over[i]) * share + f32::from(under[i]) * (1.0 - share)) as u8
        })
    }

    #[test]
    fn lyrics_stay_readable_on_any_cover() {
        // `Theme.lyrics-resting` has the same share.
        const RESTING: f32 = 0.66;
        let samples =
            [0, 90, 170, 255].map(|r| [0, 128, 255].map(|g| [0, 60, 255].map(|b| (r, g, b))));
        let samples = samples.as_flattened().as_flattened();
        for (r, g, b) in samples {
            for other in samples {
                let mut pixels = vec![Rgba8Pixel::new(*r, *g, *b, 255); 100];
                pixels.extend([Rgba8Pixel::new(other.0, other.1, other.2, 255); 60]);
                let tint = from_pixels(&pixels).expect("colours");
                let themes = [
                    (tint.dark_pair, [0xf1, 0xf3, 0xf5]),
                    (tint.light_pair, [0x1a, 0x1d, 0x21]),
                ];
                for (pair, text) in themes {
                    for ground in pair {
                        assert!(contrast(ground, text) > 4.5, "{ground} for {pixels:?}");
                        let resting = mixed(text, RESTING, ground);
                        assert!(contrast(ground, resting) > 3.0, "{ground}");
                    }
                }
            }
        }
    }

    #[test]
    fn gradients_use_two_colours_or_two_shades() {
        let is_red = |c: Color| c.red() > c.green() && c.red() > c.blue();
        let is_blue = |c: Color| c.blue() > c.green() && c.blue() > c.red();
        let mut pixels = vec![Rgba8Pixel::new(210, 40, 40, 255); 300];
        pixels.extend([Rgba8Pixel::new(40, 60, 200, 255); 150]);
        let [first, second] = from_pixels(&pixels).expect("colours").dark_pair;
        assert!(is_red(first) && is_blue(second));

        let [first, second] = tint(210, 40, 40).light_pair;
        assert!(is_red(first) && is_red(second) && first != second);

        let [first, second] = tint(255, 255, 255).dark_pair;
        assert!(first.red() == first.blue() && second.red() == second.blue());
        assert!(second.red() > 50, "not black");
    }

    #[test]
    fn keeps_the_hue_and_ignores_plain_borders() {
        let red = tint(200, 30, 30).dark;
        assert!(red.red() > red.green() && red.red() > red.blue());
        let blue = tint(30, 30, 200).light;
        assert!(blue.blue() > blue.red());

        let mut framed = vec![Rgba8Pixel::new(0, 0, 0, 255); 700];
        framed.extend([Rgba8Pixel::new(20, 160, 40, 255); 100]);
        let green = from_pixels(&framed).expect("a colour").dark;
        assert!(green.green() > green.red() && green.green() > green.blue());

        assert_eq!(from_pixels(&[]), None);
    }
}
