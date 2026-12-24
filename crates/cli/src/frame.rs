use std::path::Path;

use aioscreen_lcd::{DeviceInfo, Screen};
use aioscreen_player::{encode_jpeg, to_panel, Rotation};
use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbImage};

/// Loads an image, scales it to cover the LCD's canvas (cropping the overflow
/// around the centre), rotates it, fits it to the panel at `brightness`, and
/// encodes a JPEG the LCD accepts.
///
/// A quarter turn is made before scaling, so a portrait picture turned by 90
/// degrees still fills a wide LCD. On a square LCD the order is all the same.
pub fn jpeg_frame(
    path: &Path,
    info: &DeviceInfo,
    screen: Option<Screen>,
    rotation: Rotation,
    brightness: u8,
) -> Result<Vec<u8>, String> {
    let image =
        image::open(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let (image, tilt) = match rotation.degrees() {
        90 => (image.rotate90(), Rotation::NONE),
        180 => (image.rotate180(), Rotation::NONE),
        270 => (image.rotate270(), Rotation::NONE),
        _ => (image, rotation),
    };
    let canvas = tilt.turn(cover(image, info.canvas_size()));
    let frame = to_panel(canvas, info, screen, brightness);
    encode_jpeg(&frame, info.max_frame_bytes()).map_err(|err| err.to_string())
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
