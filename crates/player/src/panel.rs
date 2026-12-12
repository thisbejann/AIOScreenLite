//! The last step before a frame is encoded: fit the drawn canvas to the
//! physical panel, the way the Vendor App does before it captures a frame.

use aioscreen_lcd::DeviceInfo;
use image::{imageops, RgbImage};

/// The Vendor App never drives the panel at full level: it scales the user's
/// brightness by 0.8 (`brightnessRatio`) and applies it to the pixels.
const BRIGHTNESS_RATIO: f32 = 0.8;

/// Turns a canvas drawn at `info.canvas_size(..)` into a frame of
/// `info.frame_size()` and dims it to `brightness` (0 to 100). The 6.67" LCD
/// ignores the backlight command, so brightness has to be in the pixels
/// (issue #16). A canvas drawn inside the panel's [`Screen`](aioscreen_lcd::Screen) margin goes
/// below a black margin on the panel's top edge, with rounded corners, as
/// the Vendor App draws it (issue #18).
pub fn to_panel(canvas: RgbImage, info: &DeviceInfo, brightness: u8) -> RgbImage {
    let mut frame = match info.angle {
        90 => imageops::rotate90(&canvas),
        180 => imageops::rotate180(&canvas),
        270 => imageops::rotate270(&canvas),
        _ => canvas,
    };
    let (fw, fh) = info.frame_size();
    if frame.height() < fh && frame.width() == fw {
        let margin = fh - frame.height();
        let radius = info.screen().map_or(0, |s| s.corner_radius);
        round_corners(&mut frame, radius);
        let mut padded = RgbImage::new(fw, fh);
        imageops::replace(&mut padded, &frame, 0, i64::from(margin));
        frame = padded;
    }
    let scale = f32::from(brightness.min(100)) / 100.0 * BRIGHTNESS_RATIO;
    if scale < 0.999 {
        for value in frame.iter_mut() {
            *value = (f32::from(*value) * scale) as u8;
        }
    }
    frame
}

/// Blacks out what lies outside a rounded rectangle the size of `image`.
fn round_corners(image: &mut RgbImage, radius: u32) {
    let (w, h) = image.dimensions();
    let r = radius.min(w / 2).min(h / 2);
    if r == 0 {
        return;
    }
    let r2 = f64::from(r) * f64::from(r);
    for dy in 0..r {
        for dx in 0..r {
            // Distance from the corner circle's centre, at the pixel's centre.
            let (x, y) = (f64::from(r - dx) - 0.5, f64::from(r - dy) - 0.5);
            if x * x + y * y > r2 {
                for (px, py) in [
                    (dx, dy),
                    (w - 1 - dx, dy),
                    (dx, h - 1 - dy),
                    (w - 1 - dx, h - 1 - dy),
                ] {
                    image.put_pixel(px, py, image::Rgb([0, 0, 0]));
                }
            }
        }
    }
}
