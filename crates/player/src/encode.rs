use image::RgbImage;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

use crate::PlayerError;

/// The quality a frame starts at, and the most it gets.
const TOP: u8 = 95;

/// How far the quality steps, like the Vendor App's `getSizeBt` (which
/// starts at 100 and steps by 2).
const STEP: u8 = 5;

/// Encodes a JPEG of at most `max_bytes`, stepping quality down from 95 until
/// it fits.
pub fn encode_jpeg(image: &RgbImage, max_bytes: usize) -> Result<Vec<u8>, PlayerError> {
    FrameEncoder::new().encode(image, max_bytes)
}

/// Encodes a stream of frames, each starting at the quality the last one fit
/// at, so most frames cost one encode.
///
/// It tries one step higher only when the last JPEG, grown by a quarter,
/// would still fit. A step grows a frame by 1.17 to 1.44 times (measured on
/// a 1200x540 Theme from quality 80 to 95); a wrong guess costs one encode
/// more.
pub struct FrameEncoder {
    quality: u8,
    last_len: Option<usize>,
    encodes: u64,
}

impl FrameEncoder {
    pub fn new() -> Self {
        Self::starting_at(TOP)
    }

    /// Encodes the first frame at `quality`, or lower until it fits.
    pub fn starting_at(quality: u8) -> Self {
        Self {
            quality: quality.clamp(10, TOP),
            last_len: None,
            encodes: 0,
        }
    }

    /// The quality the last frame fit at.
    pub fn quality(&self) -> u8 {
        self.quality
    }

    /// How many times a JPEG was encoded, counting the ones too big to send.
    pub fn encodes(&self) -> u64 {
        self.encodes
    }

    pub fn encode(&mut self, image: &RgbImage, max_bytes: usize) -> Result<Vec<u8>, PlayerError> {
        let room = self
            .last_len
            .is_some_and(|len| len.saturating_mul(5) / 4 <= max_bytes);
        let mut quality = if room {
            self.quality.saturating_add(STEP).min(TOP)
        } else {
            self.quality
        };
        loop {
            let jpeg = encode_at(image, max_bytes, quality)?;
            self.encodes += 1;
            if jpeg.len() <= max_bytes {
                self.quality = quality;
                self.last_len = Some(jpeg.len());
                return Ok(jpeg);
            }
            if quality <= 10 {
                return Err(PlayerError::Media(format!(
                    "cannot fit the frame in {} KB even at quality {quality}",
                    max_bytes / 1024
                )));
            }
            quality = quality.saturating_sub(STEP).max(10);
        }
    }
}

impl Default for FrameEncoder {
    fn default() -> Self {
        Self::new()
    }
}

fn encode_at(image: &RgbImage, max_bytes: usize, quality: u8) -> Result<Vec<u8>, PlayerError> {
    let mut jpeg = Vec::with_capacity(max_bytes.min(4 << 20));
    let mut encoder = Encoder::new(&mut jpeg, quality);
    // 4:2:0 like the Vendor App's Chromium, and a third of the work.
    encoder.set_sampling_factor(SamplingFactor::F_2_2);
    let (width, height) = (image.width(), image.height());
    let too_big = |_| PlayerError::Media(format!("a {width}x{height} frame is too big for JPEG"));
    encoder
        .encode(
            image.as_raw(),
            u16::try_from(width).map_err(too_big)?,
            u16::try_from(height).map_err(too_big)?,
            ColorType::Rgb,
        )
        .map_err(|err| PlayerError::Media(format!("JPEG encoding failed: {err}")))?;
    Ok(jpeg)
}
