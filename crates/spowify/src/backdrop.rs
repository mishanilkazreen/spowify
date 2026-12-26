//! Draws the soft, drifting colours behind the setup.

use std::f32::consts::{GOLDEN_RATIO, TAU};

use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

/// How many window pixels one drawn pixel covers in each direction. Slint doesn't smooth scaled
/// images, so this stays small.
const SCALE: u32 = 4;
/// The most drawn pixels in each direction, which limits the cost on large screens.
const MOST: u32 = 480;
/// The colour where no blob is near.
const BETWEEN: [f32; 3] = [18.0, 86.0, 57.0];
/// How strongly `BETWEEN` shows through.
const BETWEEN_WEIGHT: f32 = 9.0;
/// A larger value gives wider and fainter blobs.
const SOFTNESS: f32 = 0.05;
/// How far a blob moves from its place, as a share of the window.
const DRIFT: f32 = 0.22;
/// How bright the top edge is, so that white text and buttons read on it.
const TOP_BRIGHTNESS: f32 = 0.65;
/// The share of the window's height over which the top edge's shade fades out.
const TOP_SHADE: f32 = 0.3;

struct Blob {
    colour: [f32; 3],
    /// The place it drifts around, as shares of the window's width and height.
    at: (f32, f32),
    /// The seconds the main swing takes across and down.
    period: (f32, f32),
}

impl Blob {
    fn centre(&self, seconds: f32) -> (f32, f32) {
        // `at` offsets the swings so that the blobs don't move together.
        (
            self.at.0 + DRIFT * wander(seconds / self.period.0 + self.at.1),
            self.at.1 + DRIFT * wander(seconds / self.period.1 + self.at.0),
        )
    }
}

/// Returns a swing between -1 and 1 that doesn't visibly repeat.
fn wander(turns: f32) -> f32 {
    // Two waves whose lengths are in the golden ratio never line up again.
    0.65 * (turns * TAU).sin() + 0.35 * (turns * GOLDEN_RATIO * TAU).sin()
}

const BLOBS: [Blob; 6] = [
    // dark green-black
    Blob {
        colour: [11.0, 36.0, 26.0],
        at: (0.06, 0.04),
        period: (23.0, 29.0),
    },
    // deep forest
    Blob {
        colour: [15.0, 76.0, 44.0],
        at: (0.0, 0.62),
        period: (31.0, 21.0),
    },
    // accent
    Blob {
        colour: [40.0, 199.0, 96.0],
        at: (0.22, 0.8),
        period: (19.0, 26.0),
    },
    // emerald
    Blob {
        colour: [14.0, 132.0, 82.0],
        at: (0.62, 0.18),
        period: (27.0, 17.0),
    },
    // mint
    Blob {
        colour: [128.0, 222.0, 170.0],
        at: (0.95, 0.52),
        period: (22.0, 33.0),
    },
    // teal
    Blob {
        colour: [12.0, 112.0, 116.0],
        at: (0.8, 0.95),
        period: (29.0, 24.0),
    },
];

/// Draws the colours for a window of this many pixels, as they are after `seconds`.
pub fn frame(window_width: u32, window_height: u32, seconds: f32) -> Image {
    let width = (window_width / SCALE).clamp(1, MOST);
    let height = (window_height / SCALE).clamp(1, MOST);
    Image::from_rgb8(paint(width, height, seconds))
}

fn paint(width: u32, height: u32, seconds: f32) -> SharedPixelBuffer<Rgb8Pixel> {
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(width, height);
    let centres = BLOBS.map(|blob| blob.centre(seconds));
    let rows = buffer.make_mut_slice().chunks_exact_mut(width as usize);
    for (y, row) in rows.enumerate() {
        let down = (y as f32 + 0.5) / height as f32;
        let brightness = TOP_BRIGHTNESS + (1.0 - TOP_BRIGHTNESS) * (down / TOP_SHADE).min(1.0);
        for (x, pixel) in row.iter_mut().enumerate() {
            let across = (x as f32 + 0.5) / width as f32;
            *pixel = colour_at(across, down, brightness, &centres);
        }
    }
    buffer
}

/// Mixes the blobs' colours, giving more weight to the nearer ones.
fn colour_at(
    across: f32,
    down: f32,
    brightness: f32,
    centres: &[(f32, f32); BLOBS.len()],
) -> Rgb8Pixel {
    let mut sum = BETWEEN.map(|part| part * BETWEEN_WEIGHT);
    let mut total = BETWEEN_WEIGHT;
    for (blob, (x, y)) in BLOBS.iter().zip(centres) {
        let near = (across - x).powi(2) + (down - y).powi(2) + SOFTNESS;
        let weight = 1.0 / (near * near);
        for (sum, part) in sum.iter_mut().zip(blob.colour) {
            *sum += part * weight;
        }
        total += weight;
    }
    let [r, g, b] = sum.map(|part| (part / total * brightness).round() as u8);
    Rgb8Pixel { r, g, b }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbouring_pixels_are_nearly_the_same_colour() {
        let (width, height) = (320, 200);
        for seconds in [0.0, 11.0, 47.0] {
            let buffer = paint(width, height, seconds);
            let pixels = buffer.as_slice();
            let close = |a: Rgb8Pixel, b: Rgb8Pixel| {
                [a.r.abs_diff(b.r), a.g.abs_diff(b.g), a.b.abs_diff(b.b)]
                    .into_iter()
                    .all(|step| step <= 4)
            };
            for (index, pixel) in pixels.iter().enumerate() {
                if (index + 1) % width as usize != 0 {
                    assert!(close(*pixel, pixels[index + 1]), "across at {index}");
                }
                if let Some(below) = pixels.get(index + width as usize) {
                    assert!(close(*pixel, *below), "down at {index}");
                }
            }
        }
    }

    #[test]
    fn the_colours_move_slowly() {
        let first = paint(64, 40, 0.0);
        let next = paint(64, 40, 0.04);
        let later = paint(64, 40, 10.0);

        for (a, b) in first.as_slice().iter().zip(next.as_slice()) {
            assert!(a.r.abs_diff(b.r) <= 1 && a.g.abs_diff(b.g) <= 1);
        }
        assert_ne!(first.as_slice(), later.as_slice());
    }

    #[test]
    fn every_colour_is_green() {
        for seconds in [0.0, 13.0, 61.0, 307.0] {
            for pixel in paint(64, 40, seconds).as_slice() {
                assert!(pixel.g > pixel.r && pixel.g >= pixel.b, "{pixel:?}");
            }
        }
    }

    #[test]
    fn a_window_without_a_size_still_gets_a_frame() {
        assert_eq!(frame(0, 0, 0.0).size().width, 1);
    }
}
