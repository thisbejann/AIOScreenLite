//! Issue #51: the player encodes each frame once, not twice. It starts where
//! the last frame fit and only tries a step higher when the last JPEG left
//! room for one.

use aioscreen_player::{encode_jpeg, FrameEncoder};
use image::{Rgb, RgbImage};

/// Busy pixels, so the JPEG's size depends on its quality.
fn noise() -> RgbImage {
    let mut seed = 0x2545_f491_u32;
    RgbImage::from_fn(320, 180, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        Rgb([r, g / 2 + 64, b])
    })
}

/// How big `image` is at `quality`.
fn size_at(image: &RgbImage, quality: u8) -> usize {
    let mut encoder = FrameEncoder::starting_at(quality);
    let jpeg = encoder.encode(image, usize::MAX >> 1).unwrap();
    assert_eq!(encoder.quality(), quality);
    jpeg.len()
}

#[test]
fn a_steady_stream_near_the_limit_costs_one_encode_a_frame() {
    let image = noise();
    // Room for quality 85 but not 90.
    let max = size_at(&image, 85) + 1;
    assert!(size_at(&image, 90) > max);

    let mut encoder = FrameEncoder::new();
    for _ in 0..10 {
        let jpeg = encoder.encode(&image, max).unwrap();
        assert!(jpeg.len() <= max);
    }
    assert_eq!(encoder.quality(), 85);
    // The first frame steps down 95, 90, 85; each later one encodes once.
    assert_eq!(encoder.encodes(), 3 + 9);
}

#[test]
fn room_under_the_limit_raises_the_quality_one_step_a_frame_up_to_95() {
    let image = noise();
    let tight = size_at(&image, 85) + 1;
    let mut encoder = FrameEncoder::new();
    encoder.encode(&image, tight).unwrap();
    assert_eq!(encoder.quality(), 85);

    let roomy = size_at(&image, 95) * 2;
    let mut climbed = Vec::new();
    for _ in 0..3 {
        encoder.encode(&image, roomy).unwrap();
        climbed.push(encoder.quality());
    }
    assert_eq!(climbed, [90, 95, 95]);
}

#[test]
fn a_frame_that_never_fits_is_an_error_not_a_loop() {
    let err = encode_jpeg(&noise(), 100).unwrap_err();
    assert!(err.to_string().contains("cannot fit"), "{err}");
}
