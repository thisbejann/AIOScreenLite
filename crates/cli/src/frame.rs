use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbImage};

/// Content rotation, clockwise, applied before scaling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    None,
    Cw90,
    Cw180,
    Cw270,
}

impl Rotation {
    pub fn from_degrees(degrees: u32) -> Option<Self> {
        match degrees % 360 {
            0 => Some(Self::None),
            90 => Some(Self::Cw90),
            180 => Some(Self::Cw180),
            270 => Some(Self::Cw270),
            _ => None,
        }
    }
}

/// Loads an image, rotates it, scales it to cover `size` (cropping the
/// overflow around the centre) and encodes a JPEG of at most `max_bytes`.
pub fn jpeg_frame(
    path: &Path,
    size: (u32, u32),
    rotation: Rotation,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let image =
        image::open(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let image = match rotation {
        Rotation::None => image,
        Rotation::Cw90 => image.rotate90(),
        Rotation::Cw180 => image.rotate180(),
        Rotation::Cw270 => image.rotate270(),
    };
    encode_under(&cover(image, size), max_bytes)
}

fn cover(image: DynamicImage, (width, height): (u32, u32)) -> RgbImage {
    let scale = f64::max(
        f64::from(width) / f64::from(image.width()),
        f64::from(height) / f64::from(image.height()),
    );
    let scaled_w = ((f64::from(image.width()) * scale).round() as u32).max(width);
    let scaled_h = ((f64::from(image.height()) * scale).round() as u32).max(height);
    let scaled = imageops::resize(&image.to_rgb8(), scaled_w, scaled_h, FilterType::Triangle);
    let x = (scaled_w - width) / 2;
    let y = (scaled_h - height) / 2;
    imageops::crop_imm(&scaled, x, y, width, height).to_image()
}

/// Steps JPEG quality down from 95 until the frame fits, like the Vendor App's
/// `getSizeBt` (which starts at 100 and steps by 2).
fn encode_under(image: &RgbImage, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut quality = 95u8;
    loop {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(image)
            .map_err(|err| format!("JPEG encoding failed: {err}"))?;
        if jpeg.len() <= max_bytes {
            return Ok(jpeg);
        }
        if quality <= 10 {
            return Err(format!(
                "cannot fit the frame in {} KB even at quality {quality}",
                max_bytes / 1024
            ));
        }
        quality -= 5;
    }
}
