//! Prepares a picture for use as a playlist cover.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageError, ImageReader, Limits, Rgb, RgbImage,
};

use crate::error::{AppError, Result};

use super::{internal, invalid};

/// Spotify's limit is 256 KB of Base64 text.
const MAX_BASE64_BYTES: usize = 256_000;
const MAX_FILE_BYTES: usize = 40 * 1024 * 1024;
const MAX_SOURCE_SIDE: u32 = 12_000;
const MAX_DECODED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SIDE: u32 = 640;
const SMALLER_SIDES: [u32; 2] = [480, 300];
const QUALITIES: [u8; 4] = [90, 80, 70, 55];

/// A square JPEG that is small enough for Spotify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistCover {
    jpeg: Vec<u8>,
}

impl PlaylistCover {
    /// Crops the middle of a JPEG or PNG file to a square and shrinks it to fit Spotify's limit.
    pub async fn from_picture(file: Vec<u8>) -> Result<Self> {
        tokio::task::spawn_blocking(move || prepare(&file))
            .await
            .map_err(|_| internal("Couldn't prepare the picture."))?
    }

    #[must_use]
    pub fn jpeg(&self) -> &[u8] {
        &self.jpeg
    }

    pub(super) fn base64(&self) -> String {
        STANDARD.encode(&self.jpeg)
    }
}

fn prepare(file: &[u8]) -> Result<PlaylistCover> {
    if file.len() > MAX_FILE_BYTES {
        return Err(too_large());
    }
    let mut picture = square(&decode(file)?);
    if let Some(cover) = compress(&picture)? {
        return Ok(cover);
    }
    for side in SMALLER_SIDES {
        if picture.width() > side {
            picture = imageops::resize(&picture, side, side, FilterType::CatmullRom);
            if let Some(cover) = compress(&picture)? {
                return Ok(cover);
            }
        }
    }
    Err(too_large())
}

/// Saves the picture in the best quality that fits. Returns `None` if none does.
fn compress(picture: &RgbImage) -> Result<Option<PlaylistCover>> {
    for quality in QUALITIES {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(picture)
            .map_err(|_| internal("Couldn't prepare the picture."))?;
        if base64::encoded_len(jpeg.len(), true).is_some_and(|length| length <= MAX_BASE64_BYTES) {
            return Ok(Some(PlaylistCover { jpeg }));
        }
    }
    Ok(None)
}

fn decode(file: &[u8]) -> Result<DynamicImage> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    let mut reader = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .map_err(|_| unreadable())?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| match error {
        ImageError::Limits(_) => too_large(),
        _ => unreadable(),
    })?;
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return Err(too_large());
    }
    // Phones save photos sideways and note the rotation in the file.
    let orientation = decoder.orientation().map_err(|_| unreadable())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Cuts out the middle square, shrinks it and puts it on white.
fn square(image: &DynamicImage) -> RgbImage {
    let (width, height) = image.dimensions();
    let side = width.min(height);
    let middle = imageops::crop_imm(image, (width - side) / 2, (height - side) / 2, side, side);
    let target = side.min(MAX_SIDE);
    let small = imageops::resize(&*middle, target, target, FilterType::CatmullRom);
    RgbImage::from_fn(target, target, |x, y| {
        let [red, green, blue, alpha] = small.get_pixel(x, y).0;
        Rgb([red, green, blue].map(|colour| on_white(colour, alpha)))
    })
}

fn on_white(colour: u8, alpha: u8) -> u8 {
    let (colour, alpha) = (u16::from(colour), u16::from(alpha));
    let mixed = (colour * alpha + 255 * (255 - alpha)) / 255;
    u8::try_from(mixed).unwrap_or(u8::MAX)
}

fn unreadable() -> AppError {
    invalid("That picture can't be opened. Choose a JPEG or PNG file.")
}

fn too_large() -> AppError {
    invalid("That picture is too large. Choose a smaller one.")
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgba, RgbaImage};

    use crate::error::ErrorKind;

    use super::*;

    fn png(image: impl Into<DynamicImage>) -> Vec<u8> {
        let mut file = Cursor::new(Vec::new());
        image.into().write_to(&mut file, ImageFormat::Png).unwrap();
        file.into_inner()
    }

    #[tokio::test]
    async fn a_picture_that_compresses_badly_still_fits() {
        let mut noise = RgbImage::new(1500, 900);
        rand::fill(&mut noise);

        let cover = PlaylistCover::from_picture(png(noise)).await.unwrap();

        assert!(cover.base64().len() <= MAX_BASE64_BYTES);
        let decoded = image::load_from_memory(cover.jpeg()).unwrap();
        assert_eq!(decoded.width(), decoded.height());
        assert!(decoded.width() >= 300);
    }

    #[test]
    fn keeps_the_middle_and_puts_transparent_parts_on_white() {
        let red = Rgba([200, 0, 0, 255]);
        let clear = Rgba([0, 0, 0, 0]);
        let blue = Rgba([0, 0, 200, 255]);
        let wide = RgbaImage::from_fn(300, 100, |x, y| match (x, y) {
            (100..200, 0..50) => red,
            (100..200, _) => clear,
            _ => blue,
        });

        let cover = prepare(&png(wide)).unwrap();

        let decoded = image::load_from_memory(cover.jpeg()).unwrap().to_rgb8();
        assert_eq!(decoded.dimensions(), (100, 100));
        let near = |x, y, expected: [u8; 3]| {
            let found = decoded.get_pixel(x, y).0;
            assert!(
                found.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 12),
                "{found:?}"
            );
        };
        near(5, 10, [200, 0, 0]);
        near(95, 10, [200, 0, 0]);
        near(50, 90, [255, 255, 255]);
    }

    #[test]
    fn refuses_other_files_and_huge_pictures() {
        let error = prepare(b"GIF89a not a picture").unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidInput);
        assert!(prepare(&vec![0; MAX_FILE_BYTES + 1]).is_err());
        let long = png(RgbImage::new(MAX_SOURCE_SIDE + 1, 1));
        assert!(prepare(&long).unwrap_err().message.contains("too large"));
    }
}
