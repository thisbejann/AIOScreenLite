use image::codecs::jpeg::JpegEncoder;
use image::RgbImage;

use crate::PlayerError;

/// Encodes a JPEG of at most `max_bytes`, stepping quality down from 95 until
/// it fits, like the Vendor App's `getSizeBt` (which starts at 100 and steps
/// by 2).
pub fn encode_jpeg(image: &RgbImage, max_bytes: usize) -> Result<Vec<u8>, PlayerError> {
    let mut quality = 95u8;
    loop {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(image)
            .map_err(|err| PlayerError::Media(format!("JPEG encoding failed: {err}")))?;
        if jpeg.len() <= max_bytes {
            return Ok(jpeg);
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
