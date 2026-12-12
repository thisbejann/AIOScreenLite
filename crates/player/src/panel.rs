//! The last step before a frame is encoded: fit the drawn canvas to the
//! physical panel, the way the Vendor App does before it captures a frame.

use aioscreen_lcd::DeviceInfo;
use image::{imageops, RgbImage};

/// The Vendor App never drives the panel at full level: it scales the user's
/// brightness by 0.8 (`brightnessRatio`) and applies it to the pixels.
const BRIGHTNESS_RATIO: f32 = 0.8;

/// Turns a canvas of `info.canvas_size()` into a frame of `info.frame_size()`
/// and dims it to `brightness` (0 to 100). The 6.67" LCD ignores the
/// backlight command, so brightness has to be in the pixels (issue #16).
pub fn to_panel(canvas: RgbImage, info: &DeviceInfo, brightness: u8) -> RgbImage {
    let mut frame = match info.angle {
        90 => imageops::rotate90(&canvas),
        180 => imageops::rotate180(&canvas),
        270 => imageops::rotate270(&canvas),
        _ => canvas,
    };
    let scale = f32::from(brightness.min(100)) / 100.0 * BRIGHTNESS_RATIO;
    if scale < 0.999 {
        for value in frame.iter_mut() {
            *value = (f32::from(*value) * scale) as u8;
        }
    }
    frame
}
