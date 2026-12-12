use std::io::BufReader;
use std::time::Duration;

use aioscreen_theme::{Library, MediaKind, Placement, Theme};
use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbImage};

use crate::PlayerError;

/// What the player draws widgets over. A static picture is one frame; the
/// video Frame Cache (#5) will hand out a new frame at its own rate.
pub trait Backdrop {
    /// The frame to show `elapsed` after the player started, with a number
    /// that changes whenever the picture does. The player re-sends a frame
    /// when this number or any widget text changes.
    fn frame(&mut self, elapsed: Duration) -> (&RgbImage, u64);

    /// How long from `elapsed` until the picture changes; `None` when it
    /// never does.
    fn next_change(&self, elapsed: Duration) -> Option<Duration> {
        let _ = elapsed;
        None
    }
}

/// A Background that is a single picture. It is composed once.
pub struct StaticBackdrop(pub RgbImage);

impl Backdrop for StaticBackdrop {
    fn frame(&mut self, _elapsed: Duration) -> (&RgbImage, u64) {
        (&self.0, 0)
    }
}

/// Composes the Theme's static Background at `frame_size`: a black canvas
/// with the picture placed where the Theme puts it.
pub fn load_scene(
    theme: &Theme,
    library: &Library,
    frame_size: (u32, u32),
) -> Result<StaticBackdrop, PlayerError> {
    let (fw, fh) = frame_size;
    let mut canvas = RgbImage::new(fw, fh);
    if let Some(media) = &theme.background.media {
        if media.kind == MediaKind::Video {
            return Err(PlayerError::Unsupported(format!(
                "Theme \"{}\" has a video Background ({}); video playback is not built yet",
                theme.label, media.path
            )));
        }
        let path = library.media_path(&media.path);
        let Placement {
            x,
            y,
            width,
            height,
        } = theme.background.placement;
        let px = |percent: f64, of: u32| (percent / 100.0 * f64::from(of)).round() as i64;
        let (bw, bh) = (px(width, fw).max(1) as u32, px(height, fh).max(1) as u32);
        let picture = load_cover(&path, (bw, bh))?;
        imageops::replace(&mut canvas, &picture, px(x, fw), px(y, fh));
    }
    Ok(StaticBackdrop(canvas))
}

/// Loads a picture scaled to cover `size`, cropping the overflow around the
/// centre. JPEGs are decoded at a reduced size straight from the file, so a
/// huge wallpaper never has to sit in memory at full resolution.
fn load_cover(path: &std::path::Path, size: (u32, u32)) -> Result<RgbImage, PlayerError> {
    let fail = |why: String| PlayerError::Media(format!("cannot read {}: {why}", path.display()));
    let file = std::fs::File::open(path).map_err(|e| fail(e.to_string()))?;
    let is_jpeg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"));
    let image = match is_jpeg.then(|| decode_jpeg_reduced(file, size)) {
        Some(Some(image)) => image,
        _ => image::open(path)
            .map_err(|e| fail(e.to_string()))?
            .to_rgb8(),
    };
    Ok(cover(image, size))
}

/// `None` when the JPEG is not plain RGB or grey, so the caller falls back.
fn decode_jpeg_reduced(file: std::fs::File, size: (u32, u32)) -> Option<RgbImage> {
    let mut decoder = jpeg_decoder::Decoder::new(BufReader::new(file));
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    // Ask for the cover size so the reduction never goes below what is drawn.
    let scale = f64::max(
        f64::from(size.0) / f64::from(info.width),
        f64::from(size.1) / f64::from(info.height),
    );
    let want_w = (f64::from(info.width) * scale).ceil() as u16;
    let want_h = (f64::from(info.height) * scale).ceil() as u16;
    decoder.scale(want_w, want_h).ok()?;
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => RgbImage::from_raw(w, h, pixels),
        jpeg_decoder::PixelFormat::L8 => {
            let rgb = pixels.iter().flat_map(|&l| [l, l, l]).collect();
            RgbImage::from_raw(w, h, rgb)
        }
        _ => None,
    }
}

fn cover(image: RgbImage, (width, height): (u32, u32)) -> RgbImage {
    let scale = f64::max(
        f64::from(width) / f64::from(image.width()),
        f64::from(height) / f64::from(image.height()),
    );
    let scaled_w = ((f64::from(image.width()) * scale).round() as u32).max(width);
    let scaled_h = ((f64::from(image.height()) * scale).round() as u32).max(height);
    let scaled = if (scaled_w, scaled_h) == image.dimensions() {
        image
    } else {
        imageops::resize(
            &DynamicImage::ImageRgb8(image).to_rgb8(),
            scaled_w,
            scaled_h,
            FilterType::Triangle,
        )
    };
    let x = (scaled_w - width) / 2;
    let y = (scaled_h - height) / 2;
    imageops::crop_imm(&scaled, x, y, width, height).to_image()
}
