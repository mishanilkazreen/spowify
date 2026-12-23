//! Draws pictures for playlists that have none. A playlist always gets the same one.

use crate::covers::Pixels;

type Colour = [u8; 3];

/// The background and the two colours on it.
const PALETTES: [[Colour; 3]; 12] = [
    [[24, 58, 74], [244, 170, 104], [240, 226, 200]],
    [[92, 44, 66], [240, 148, 130], [250, 210, 176]],
    [[232, 220, 190], [44, 94, 80], [214, 110, 70]],
    [[58, 48, 112], [170, 152, 236], [250, 200, 120]],
    [[240, 196, 92], [60, 62, 96], [226, 104, 74]],
    [[30, 84, 82], [138, 208, 190], [246, 232, 178]],
    [[204, 220, 236], [56, 92, 156], [240, 132, 110]],
    [[178, 70, 52], [250, 206, 150], [76, 30, 44]],
    [[38, 42, 54], [226, 92, 110], [120, 186, 220]],
    [[150, 176, 130], [38, 66, 52], [246, 240, 214]],
    [[238, 176, 186], [126, 44, 84], [252, 238, 226]],
    [[66, 120, 160], [20, 40, 66], [250, 214, 110]],
];

/// Each design takes a point in a unit square and returns the colour's place in the palette.
type Design = fn(f32, f32) -> usize;
const DESIGNS: [Design; 12] = [
    sun, stairs, rings, window, dunes, quarters, rain, moon, fan, checks, bars, blocks,
];

/// Samples per pixel in each direction, for smooth edges.
const SAMPLES: u32 = 3;

/// Draws the picture for a playlist, `side` pixels wide.
pub fn draw(uri: &str, side: u32) -> Pixels {
    let hash = hash(uri);
    let pick = |shift: u32, count: usize| (hash >> shift) as usize % count;
    let design = DESIGNS[pick(8, DESIGNS.len())];
    let palette = PALETTES[pick(24, PALETTES.len())];
    let (mirrored, swapped) = (pick(40, 2) == 1, pick(48, 2) == 1);

    let mut pixels = Pixels::new(side, side);
    let scale = 1.0 / (side * SAMPLES) as f32;
    let position = |pixel: u32, sample: u32| ((pixel * SAMPLES + sample) as f32 + 0.5) * scale;
    for (index, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let index = index as u32;
        let (column, row) = (index % side, index / side);
        let mut sums = [0_u32; 3];
        for down in 0..SAMPLES {
            for across in 0..SAMPLES {
                let x = position(column, across);
                let x = if mirrored { 1.0 - x } else { x };
                let place = match design(x, position(row, down)) {
                    1 if swapped => 2,
                    2 if swapped => 1,
                    place => place,
                };
                for (sum, channel) in sums.iter_mut().zip(palette[place]) {
                    *sum += u32::from(channel);
                }
            }
        }
        let [r, g, b] = sums.map(|sum| (sum / (SAMPLES * SAMPLES)) as u8);
        *pixel = slint::Rgba8Pixel::new(r, g, b, 255);
    }
    pixels
}

/// Hashes with FNV-1a, which gives the same result on every start and version, then mixes the bits.
fn hash(text: &str) -> u64 {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let mixed = (hash ^ (hash >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
    mixed ^ (mixed >> 32)
}

fn away(x: f32, y: f32, from_x: f32, from_y: f32) -> f32 {
    (x - from_x).hypot(y - from_y)
}

fn sun(x: f32, y: f32) -> usize {
    match () {
        () if y > 0.64 => 1,
        () if away(x, y, 0.62, 0.42) < 0.2 => 2,
        () => 0,
    }
}

fn stairs(x: f32, y: f32) -> usize {
    let step = (x * 5.0).floor() / 5.0;
    if y > 0.8 - step {
        1 + usize::from((x * 5.0) as u32 % 2 == 1)
    } else {
        0
    }
}

fn rings(x: f32, y: f32) -> usize {
    match away(x, y, 0.5, 0.5) {
        far if far > 0.42 => 0,
        far if far > 0.32 => 1,
        far if far > 0.2 => 0,
        _ => 2,
    }
}

fn window(x: f32, y: f32) -> usize {
    let pane = |at: f32| match at {
        at if (0.18..0.46).contains(&at) => Some(0),
        at if (0.54..0.82).contains(&at) => Some(1),
        _ => None,
    };
    match (pane(x), pane(y)) {
        (Some(across), Some(down)) => 1 + usize::from(across != down),
        _ => 0,
    }
}

fn dunes(x: f32, y: f32) -> usize {
    match () {
        () if y > 0.72 + 0.09 * (x * 7.0 + 2.0).sin() => 1,
        () if y > 0.48 + 0.11 * (x * 5.0).sin() => 2,
        () => 0,
    }
}

fn quarters(x: f32, y: f32) -> usize {
    let (right, low) = (x >= 0.5, y >= 0.5);
    let (inner_x, inner_y) = (x % 0.5, y % 0.5);
    let corner = if right == low { 0.0 } else { 0.5 };
    if away(inner_x, inner_y, corner, 0.0) < 0.5 {
        1 + usize::from(low)
    } else {
        0
    }
}

fn rain(x: f32, y: f32) -> usize {
    let column = (x * 6.0) as usize;
    let start = [0.12, 0.36, 0.2, 0.48, 0.1, 0.3][column.min(5)];
    let on_line = (x * 6.0 - column as f32 - 0.5).abs() < 0.17;
    if on_line && (start..start + 0.42).contains(&y) {
        1 + column % 2
    } else {
        0
    }
}

fn moon(x: f32, y: f32) -> usize {
    match () {
        () if away(x, y, 0.45, 0.5) < 0.31 && away(x, y, 0.6, 0.42) > 0.27 => 1,
        () if away(x, y, 0.74, 0.26) < 0.05 => 2,
        () => 0,
    }
}

fn fan(x: f32, y: f32) -> usize {
    let angle = (1.0 - y).atan2(x) / std::f32::consts::FRAC_PI_2;
    if away(x, y, 0.0, 1.0) < 0.9 {
        [1, 0, 2, 0, 1, 0, 2][((angle * 7.0) as usize).min(6)]
    } else {
        0
    }
}

fn checks(x: f32, y: f32) -> usize {
    let (across, down) = (x * 4.0, y * 4.0);
    let is_dot = away(across.fract(), down.fract(), 0.5, 0.5) < 0.33;
    if is_dot {
        1 + (across as usize + down as usize) % 2
    } else {
        0
    }
}

fn bars(x: f32, y: f32) -> usize {
    let slope = (x + y) * 3.0;
    [0, 1, 0, 2, 0, 1][(slope as usize).min(5)]
}

fn blocks(x: f32, y: f32) -> usize {
    match () {
        () if x < 0.38 && y > 0.3 => 1,
        () if x > 0.52 && y < 0.56 => 2,
        () if x > 0.52 && y > 0.7 => 1,
        () => 0,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_playlist_always_gets_the_same_picture() {
        let picture = || draw("spotify:playlist:p1", 44).as_bytes().to_vec();
        assert_eq!(picture(), picture());
        // Changing the hash would change the pictures of everyone's playlists.
        assert_eq!(hash("spotify:playlist:p1"), 9_151_847_911_499_837_867);
    }

    #[test]
    fn many_playlists_get_different_pictures() {
        let pictures: HashSet<Vec<u8>> = (0..50)
            .map(|n| {
                draw(&format!("spotify:playlist:{n:022}"), 20)
                    .as_bytes()
                    .to_vec()
            })
            .collect();

        assert!(pictures.len() >= 45, "only {} of 50", pictures.len());
    }

    #[test]
    fn every_design_uses_the_whole_palette() {
        for (number, design) in DESIGNS.iter().enumerate() {
            let places: HashSet<usize> = (0..400)
                .map(|n| design((n % 20) as f32 / 20.0 + 0.02, (n / 20) as f32 / 20.0 + 0.02))
                .collect();
            assert_eq!(places, HashSet::from([0, 1, 2]), "design {number}");
        }
    }
}
