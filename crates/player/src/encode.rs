use image::RgbImage;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

use crate::PlayerError;

/// Encodes a JPEG of at most `max_bytes`, stepping quality down from 95 until
/// it fits, like the Vendor App's `getSizeBt` (which starts at 100 and steps
/// by 2).
pub fn encode_jpeg(image: &RgbImage, max_bytes: usize) -> Result<Vec<u8>, PlayerError> {
    encode_jpeg_from(image, max_bytes, 95).map(|(jpeg, _)| jpeg)
}

/// Like [`encode_jpeg`], but steps down from `start` and also returns the
/// quality that fit. A video feeds that back (plus one step) into the next
/// frame, which is usually about as big, so most frames cost one encode.
pub fn encode_jpeg_from(
    image: &RgbImage,
    max_bytes: usize,
    start: u8,
) -> Result<(Vec<u8>, u8), PlayerError> {
    let mut quality = start.clamp(10, 95);
    loop {
        let mut jpeg = Vec::with_capacity(max_bytes);
        let mut encoder = Encoder::new(&mut jpeg, quality);
        // 4:2:0 like the Vendor App's Chromium, and a third of the work.
        encoder.set_sampling_factor(SamplingFactor::F_2_2);
        let (width, height) = (image.width(), image.height());
        let too_big =
            |_| PlayerError::Media(format!("a {width}x{height} frame is too big for JPEG"));
        encoder
            .encode(
                image.as_raw(),
                u16::try_from(width).map_err(too_big)?,
                u16::try_from(height).map_err(too_big)?,
                ColorType::Rgb,
            )
            .map_err(|err| PlayerError::Media(format!("JPEG encoding failed: {err}")))?;
        if jpeg.len() <= max_bytes {
            return Ok((jpeg, quality));
        }
        if quality <= 10 {
            return Err(PlayerError::Media(format!(
                "cannot fit the frame in {} KB even at quality {quality}",
                max_bytes / 1024
            )));
        }
        quality -= 5;
    }
}
