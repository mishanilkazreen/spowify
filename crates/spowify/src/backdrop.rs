//! Draws the soft, drifting colours behind the setup.

use std::f32::consts::TAU;

use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

/// How many window pixels one drawn pixel covers in each direction. Slint doesn't smooth scaled
/// images, so this stays small.
const SCALE: u32 = 4;
/// The most drawn pixels in each direction, which limits the cost on large screens.
const MOST: u32 = 480;
/// The colour where no blob is near.
const BETWEEN: [f32; 3] = [200.0, 180.0, 218.0];
/// How strongly `BETWEEN` shows through.
const BETWEEN_WEIGHT: f32 = 9.0;
/// A larger value gives wider and fainter blobs.
const SOFTNESS: f32 = 0.05;
/// How far a blob moves from its place, as a share of the window.
const DRIFT: f32 = 0.1;

struct Blob {
    colour: [f32; 3],
    /// The place it drifts around, as shares of the window's width and height.
    at: (f32, f32),
    /// The seconds one swing takes across and down.
    period: (f32, f32),
}

impl Blob {
    fn centre(&self, seconds: f32) -> (f32, f32) {
        // `at` offsets the swings so that the blobs don't move together.
        let across = (seconds / self.period.0 + self.at.1) * TAU;
        let down = (seconds / self.period.1 + self.at.0) * TAU;
        (
            self.at.0 + DRIFT * across.sin(),
            self.at.1 + DRIFT * down.cos(),
        )
    }
}

const BLOBS: [Blob; 6] = [
    Blob {
        colour: [246.0, 244.0, 255.0],
        at: (0.06, 0.04),
        period: (31.0, 37.0),
    },
    Blob {
        colour: [191.0, 224.0, 234.0],
        at: (0.0, 0.46),
        period: (43.0, 29.0),
    },
    Blob {
        colour: [244.0, 113.0, 120.0],
        at: (0.25, 0.75),
        period: (27.0, 34.0),
    },
    Blob {
        colour: [156.0, 140.0, 245.0],
        at: (0.6, 0.18),
        period: (36.0, 26.0),
    },
    Blob {
        colour: [245.0, 160.0, 250.0],
        at: (0.97, 0.5),
        period: (29.0, 41.0),
    },
    Blob {
        colour: [106.0, 156.0, 250.0],
        at: (0.82, 0.94),
        period: (39.0, 32.0),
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
        for (x, pixel) in row.iter_mut().enumerate() {
            let across = (x as f32 + 0.5) / width as f32;
            *pixel = colour_at(across, down, &centres);
        }
    }
    buffer
}

/// Mixes the blobs' colours, giving more weight to the nearer ones.
fn colour_at(across: f32, down: f32, centres: &[(f32, f32); BLOBS.len()]) -> Rgb8Pixel {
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
    let [r, g, b] = sum.map(|part| (part / total).round() as u8);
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
    fn a_window_without_a_size_still_gets_a_frame() {
        assert_eq!(frame(0, 0, 0.0).size().width, 1);
    }
}
