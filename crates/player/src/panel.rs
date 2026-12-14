//! The last step before a frame is encoded: fit the drawn canvas to the
//! physical panel, the way the Vendor App does before it captures a frame.

use aioscreen_lcd::{DeviceInfo, Screen};
use image::{imageops, RgbImage};

use crate::Bounds;

/// The Vendor App never drives the panel at full level: it scales the user's
/// brightness by 0.8 (`brightnessRatio`) and applies it to the pixels.
const BRIGHTNESS_RATIO: f32 = 0.8;

/// Turns a canvas of `info.canvas_size()` into a frame of `info.frame_size()`
/// and dims it to `brightness` (0 to 100). The 6.67" LCD ignores the
/// backlight command, so brightness has to be in the pixels (issue #16).
///
/// With a `screen` ([`crate::Settings::screen`]), the frame moves down the
/// panel by the margin, leaving black at the panel's top edge, and its far
/// end is cut off, with the corners at the margin rounded (issue #18). The
/// Vendor App does the same: its capture window has the panel's size and
/// gives the Theme's box `marginTop` without shrinking it, so the Theme keeps
/// its scale and its widgets keep their places.
pub fn to_panel(
    canvas: RgbImage,
    info: &DeviceInfo,
    screen: Option<Screen>,
    brightness: u8,
) -> RgbImage {
    let mut frame = turn(canvas, info.angle);
    if let Some(screen) = screen {
        let margin = screen.margin_top.min(frame.height());
        round_top_corners(&mut frame, screen.corner_radius);
        let mut shifted = RgbImage::new(frame.width(), frame.height());
        imageops::replace(&mut shifted, &frame, 0, i64::from(margin));
        frame = shifted;
    }
    let scale = f32::from(brightness.min(100)) / 100.0 * BRIGHTNESS_RATIO;
    if scale < 0.999 {
        for value in frame.iter_mut() {
            *value = (f32::from(*value) * scale) as u8;
        }
    }
    frame
}

/// What the panel does with a canvas's edge through a `screen`, in canvas
/// pixels: for an editor to draw over its picture of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelMarks {
    /// The strip of the canvas the panel does not show.
    pub cut: Bounds,
    /// The black margin the panel shows instead, beyond the opposite edge.
    pub margin: Bounds,
    /// The middle of the camera hole, inside the margin.
    pub hole: (f64, f64),
}

/// [`PanelMarks`] for a panel mounted at `info.angle`. The margin lies along
/// the panel's own top edge, where the camera hole is.
pub fn panel_marks(info: &DeviceInfo, screen: Screen) -> PanelMarks {
    let (w, h) = info.canvas_size();
    let (w, h) = (f64::from(w), f64::from(h));
    let m = f64::from(screen.margin_top);
    let strip = |left, top, width, height| Bounds {
        left,
        top,
        width,
        height,
    };
    // Which canvas edge is the panel's top.
    let (cut, margin) = match info.angle {
        90 => (strip(w - m, 0.0, m, h), strip(-m, 0.0, m, h)),
        180 => (strip(0.0, 0.0, w, m), strip(0.0, h, w, m)),
        270 => (strip(0.0, 0.0, m, h), strip(w, 0.0, m, h)),
        _ => (strip(0.0, h - m, w, m), strip(0.0, -m, w, m)),
    };
    let hole = (
        margin.left + margin.width / 2.0,
        margin.top + margin.height / 2.0,
    );
    PanelMarks { cut, margin, hole }
}

/// Blacks out, on a canvas, what the panel does not show of it through
/// `screen`: the far strip the margin pushes off the panel and the rounded
/// corners. Nothing moves, so the Theme's coordinates still hold.
pub fn mask_unseen(canvas: RgbImage, info: &DeviceInfo, screen: Screen) -> RgbImage {
    let mut frame = turn(canvas, info.angle);
    round_top_corners(&mut frame, screen.corner_radius);
    let (w, h) = frame.dimensions();
    for y in h - screen.margin_top.min(h)..h {
        for x in 0..w {
            frame.put_pixel(x, y, image::Rgb([0, 0, 0]));
        }
    }
    turn(frame, (360 - info.angle) % 360)
}

fn turn(image: RgbImage, angle: u32) -> RgbImage {
    match angle {
        90 => imageops::rotate90(&image),
        180 => imageops::rotate180(&image),
        270 => imageops::rotate270(&image),
        _ => image,
    }
}

/// Blacks out the top corners of `image` outside circles of `radius`.
fn round_top_corners(image: &mut RgbImage, radius: u32) {
    let (w, h) = image.dimensions();
    let r = radius.min(w / 2).min(h);
    let r2 = f64::from(r) * f64::from(r);
    for dy in 0..r {
        for dx in 0..r {
            // Distance from the corner circle's centre, at the pixel's centre.
            let (x, y) = (f64::from(r - dx) - 0.5, f64::from(r - dy) - 0.5);
            if x * x + y * y > r2 {
                image.put_pixel(dx, dy, image::Rgb([0, 0, 0]));
                image.put_pixel(w - 1 - dx, dy, image::Rgb([0, 0, 0]));
            }
        }
    }
}
