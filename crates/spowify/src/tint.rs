//! Picks background colours from covers and keeps text on them readable.

use slint::{Color, Rgba8Pixel};

/// The brightness of the background in the dark and light themes, as relative luminance.
const DARK_LUMINANCE: f32 = 0.09;
const LIGHT_LUMINANCE: f32 = 0.55;
/// Limits how strong the colour can be.
const MAX_SATURATION: f32 = 0.55;
/// Only checks every seventh pixel, which is enough to find the main colour.
const STEP: usize = 7;

/// A background colour for each theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverTint {
    pub dark: Color,
    pub light: Color,
}

/// Finds the main colour of a cover. Returns `None` for an empty image.
pub fn from_pixels(pixels: &[Rgba8Pixel]) -> Option<CoverTint> {
    let (mut sums, mut total) = ([0.0_f32; 3], 0.0_f32);
    for pixel in pixels.iter().step_by(STEP) {
        let channels = [pixel.r, pixel.g, pixel.b].map(f32::from);
        let most = channels.iter().copied().fold(0.0, f32::max);
        let least = channels.iter().copied().fold(255.0, f32::min);
        // Colourful pixels count more, so that black borders don't decide the colour.
        let weight = 1.0 + most - least;
        for (sum, channel) in sums.iter_mut().zip(channels) {
            *sum += channel * weight;
        }
        total += weight;
    }
    if total == 0.0 {
        return None;
    }
    let (hue, saturation) = hue_and_saturation(sums.map(|sum| sum / total / 255.0));
    let saturation = saturation.min(MAX_SATURATION);
    Some(CoverTint {
        dark: with_luminance(hue, saturation, DARK_LUMINANCE),
        light: with_luminance(hue, saturation, LIGHT_LUMINANCE),
    })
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

/// Converts a colour to RGB. `hue` goes from 0 to 6.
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
