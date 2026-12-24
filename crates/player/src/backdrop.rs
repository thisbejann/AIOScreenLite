use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use aioscreen_theme::{Library, MediaKind, Placement, Theme, VIDEO_EXTENSIONS};
use image::imageops::{self, FilterType};
use image::RgbImage;

use crate::frame_cache::{
    ffmpeg_command, find_ffmpeg, BuildProgress, CacheHold, CacheRequest, FrameCache,
    FrameCacheStore, MAX_FPS,
};
use crate::{PlayerError, Rotation};

/// What the player draws widgets over. A static picture is one frame; the
/// video Frame Cache hands out a new frame at its own rate.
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

    /// Frames per second, or `None` when the picture never changes.
    fn rate(&self) -> Option<u32> {
        None
    }

    /// Keeps the Frame Cache it plays from eviction, also after it is
    /// dropped; `None` when it plays none.
    fn cache_hold(&self) -> Option<CacheHold> {
        None
    }

    /// How many pictures a still of this Background can be chosen from.
    fn frames(&self) -> usize {
        1
    }

    /// Picture `n` of them, the last one past the end.
    fn picture_at(&mut self, n: usize) -> &RgbImage {
        let _ = n;
        self.frame(Duration::ZERO).0
    }
}

/// The Background's video as cached frames, looped. Frame `n` shows from
/// `n / fps` and the loop wraps from the last frame to the first on that same
/// beat, so the seam is as long as any other frame.
pub struct VideoBackdrop {
    cache: FrameCache,
    fps: u64,
    picture: RgbImage,
    shown: usize,
    /// The cached JPEG `picture` was decoded from.
    jpeg: Vec<u8>,
    /// The next frame's JPEG, read here to compare before decoding.
    next: Vec<u8>,
    /// Changes only when `picture` does: a GIF cached at a higher rate than
    /// its own repeats frames, and a repeat is not drawn again.
    picture_id: u64,
    /// Every frame is the same picture, as ffmpeg makes of a one-frame GIF:
    /// it is shown once and never re-sent.
    motionless: bool,
}

impl VideoBackdrop {
    /// Opens on the first frame; a cache whose frames do not decode is an
    /// error here, not mid-playback.
    pub fn new(mut cache: FrameCache) -> Result<Self, PlayerError> {
        let mut jpeg = Vec::new();
        cache.read(0, &mut jpeg)?;
        let picture = decode_frame(&jpeg)?;
        // Only a short cache is checked: a one-frame GIF makes a few frames,
        // and a long cache is a video, which plays as before. A moving
        // picture differs at frame 1, so this reads one frame more.
        let mut other = Vec::new();
        let motionless = cache.len() <= MAX_FPS as usize
            && (1..cache.len()).all(|n| cache.read(n, &mut other).is_ok() && other == jpeg);
        Ok(Self {
            fps: u64::from(cache.fps()),
            cache,
            picture,
            shown: 0,
            jpeg,
            next: Vec::new(),
            picture_id: 0,
            motionless,
        })
    }

    fn index_at(&self, elapsed: Duration) -> usize {
        (elapsed.as_nanos() as u64 * self.fps / 1_000_000_000) as usize % self.cache.len()
    }

    /// Makes `picture` the cache's frame `index`; one that fails to read or
    /// decode leaves the previous picture up. A frame whose bytes match the
    /// picture's is not decoded again.
    fn show(&mut self, index: usize) {
        if self.shown == index {
            return;
        }
        self.shown = index;
        if self.cache.read(index, &mut self.next).is_err() || self.next == self.jpeg {
            return;
        }
        if let Ok(picture) = decode_frame(&self.next) {
            self.picture = picture;
            std::mem::swap(&mut self.jpeg, &mut self.next);
            self.picture_id += 1;
        }
    }
}

fn decode_frame(jpeg: &[u8]) -> Result<RgbImage, PlayerError> {
    use image::{ColorType, ImageDecoder};
    let bad = |why: String| PlayerError::Media(format!("a cached frame does not decode: {why}"));
    let decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(jpeg))
        .map_err(|e| bad(e.to_string()))?;
    let (width, height) = decoder.dimensions();
    if decoder.color_type() != ColorType::Rgb8 {
        return Err(bad("not RGB".to_owned()));
    }
    let mut pixels = vec![0; decoder.total_bytes() as usize];
    decoder
        .read_image(&mut pixels)
        .map_err(|e| bad(e.to_string()))?;
    RgbImage::from_raw(width, height, pixels).ok_or_else(|| bad("short".to_owned()))
}

impl Backdrop for VideoBackdrop {
    fn frame(&mut self, elapsed: Duration) -> (&RgbImage, u64) {
        if self.motionless {
            return (&self.picture, 0);
        }
        let index = self.index_at(elapsed);
        self.show(index);
        (&self.picture, self.picture_id)
    }

    fn rate(&self) -> Option<u32> {
        (!self.motionless).then(|| self.cache.fps())
    }

    fn cache_hold(&self) -> Option<CacheHold> {
        Some(self.cache.hold())
    }

    fn frames(&self) -> usize {
        if self.motionless {
            1
        } else {
            self.cache.len()
        }
    }

    fn picture_at(&mut self, n: usize) -> &RgbImage {
        if !self.motionless {
            self.show(n.min(self.cache.len() - 1));
        }
        &self.picture
    }

    fn next_change(&self, elapsed: Duration) -> Option<Duration> {
        if self.motionless {
            return None;
        }
        let now = elapsed.as_nanos() as u64;
        let beat = now * self.fps / 1_000_000_000 + 1;
        let at = (beat * 1_000_000_000).div_ceil(self.fps);
        Some(Duration::from_nanos(at - now))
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
/// with the picture placed where the Theme puts it. A GIF gives its first
/// frame.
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
                "Theme \"{}\" has a video Background ({}); load it with load_backdrop",
                theme.label, media.path
            )));
        }
        let path = library.media_path(&media.path);
        let (left, top, w, h) = crop_window(&theme.background.placement, frame_size);
        let picture = load_cover(&path, (w, h))?;
        let window = imageops::crop_imm(&picture, (-left) as u32, (-top) as u32, fw, fh).to_image();
        imageops::replace(&mut canvas, &window, 0, 0);
    }
    Ok(StaticBackdrop(canvas))
}

/// The Background's crop window as a box on the frame: the picture scaled
/// so the window fills the frame, placed so the window lands on it. x and y
/// are zero or less; the box always covers the frame.
///
/// The Vendor App's x, y, width and height are a crop window on the picture,
/// in percent of the picture, scaled to fill the LCD: the "Space" Theme's
/// 2.75 / 0 / 95.23 / 100 on a 15000×6428 picture is exactly the LCD's
/// 2.22:1 (issue #16, compared with the Vendor App's own preview).
fn crop_window(placement: &Placement, (fw, fh): (u32, u32)) -> (i64, i64, u32, u32) {
    // The one place the sizes are held in bounds, shared with the editor.
    let held = placement.held();
    let (cw, ch) = (held.width, held.height);
    let w = (f64::from(fw) * 100.0 / cw).round().max(1.0) as u32;
    let h = (f64::from(fh) * 100.0 / ch).round().max(1.0) as u32;
    let at = |percent: f64, of: u32, room: u32| {
        -i64::from(((percent.max(0.0) / 100.0 * f64::from(of)).round() as u32).min(room))
    };
    (
        at(placement.x, w, w.saturating_sub(fw)),
        at(placement.y, h, h.saturating_sub(fh)),
        w.max(fw),
        h.max(fh),
    )
}

/// How Backgrounds are prepared for one LCD, and where video frames are cached.
#[derive(Clone)]
pub struct VideoOptions {
    /// A configured ffmpeg; `None` searches PATH, then the Vendor App's copy.
    pub ffmpeg: Option<PathBuf>,
    pub cache_root: PathBuf,
    pub cache_limit_bytes: u64,
    /// Frames per second, 1 to [`MAX_FPS`].
    pub fps: u32,
    /// How the LCD's picture is turned. Every Background is prepared turned,
    /// a video in its Frame Cache, so playback does not turn it again.
    pub rotation: Rotation,
}

/// The Theme's Background as something to play: a still picture, or its
/// video or GIF through the Frame Cache (built on first use).
pub fn load_backdrop(
    theme: &Theme,
    library: &Library,
    frame_size: (u32, u32),
    max_frame_bytes: usize,
    video: &VideoOptions,
) -> Result<Box<dyn Backdrop>, PlayerError> {
    load_backdrop_reporting(theme, library, frame_size, max_frame_bytes, video, None)
}

/// [`load_backdrop`], telling `progress` how far the Frame Cache build gets.
pub fn load_backdrop_reporting(
    theme: &Theme,
    library: &Library,
    frame_size: (u32, u32),
    max_frame_bytes: usize,
    video: &VideoOptions,
    progress: Option<&BuildProgress>,
) -> Result<Box<dyn Backdrop>, PlayerError> {
    let still = || {
        load_scene(theme, library, frame_size)
            .map(|scene| StaticBackdrop(video.rotation.turn(scene.0)))
    };
    let Some(media) = theme.background.media.as_ref().filter(|m| m.kind.moves()) else {
        return Ok(Box::new(still()?));
    };
    let path = library.media_path(&media.path);
    if !path.is_file() {
        return Err(PlayerError::Media(format!(
            "the Background {} is missing",
            path.display()
        )));
    }
    let (x, y, w, h) = crop_window(&theme.background.placement, frame_size);
    let store = FrameCacheStore::new(&video.cache_root, video.cache_limit_bytes);
    let built = store.ensure_reporting(
        || find_ffmpeg(video.ffmpeg.as_deref()),
        &CacheRequest {
            theme_id: &theme.id,
            video: &path,
            frame_size,
            area: (x, y, w, h),
            rotation: video.rotation,
            fps: video.fps.clamp(1, MAX_FPS),
            max_frame_bytes,
        },
        progress,
    );
    let cache = match built {
        Ok(cache) => cache,
        // A GIF still has its first frame to show without ffmpeg.
        Err(why) if media.kind == MediaKind::Animation => {
            eprintln!("aioscreen: \"{}\" shows its GIF still: {why}", theme.label);
            return Ok(Box::new(still()?));
        }
        Err(why) => return Err(why),
    };
    Ok(Box::new(VideoBackdrop::new(cache)?))
}

/// The size in pixels of a picture or video, which also checks that it is
/// one: a picture by its header, a video by the first frame `ffmpeg` (found as
/// for a Frame Cache) decodes of it, turned as it plays.
pub fn media_size(path: &Path, ffmpeg: Option<&Path>) -> Result<(u32, u32), PlayerError> {
    let fail = |why: String| PlayerError::Media(format!("cannot read {}: {why}", path.display()));
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        return image::image_dimensions(path).map_err(|e| fail(e.to_string()));
    }
    let mut command = ffmpeg_command(&find_ffmpeg(ffmpeg)?);
    command
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-frames:v", "1"])
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p"])
        .args(["-f", "image2pipe", "-"])
        .stdin(Stdio::null());
    let out = command
        .output()
        .map_err(|e| fail(format!("cannot run ffmpeg: {e}")))?;
    if !out.status.success() || out.stdout.is_empty() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(fail(format!("ffmpeg found no video in it: {}", why.trim())));
    }
    image::ImageReader::with_format(std::io::Cursor::new(out.stdout), image::ImageFormat::Jpeg)
        .into_dimensions()
        .map_err(|e| fail(e.to_string()))
}

/// Loads a picture scaled to cover `size`, cropping the overflow around the
/// centre. JPEGs are decoded at a reduced size straight from the file, so a
/// huge wallpaper never has to sit in memory at full resolution.
fn load_cover(path: &Path, size: (u32, u32)) -> Result<RgbImage, PlayerError> {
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
    // Past u16 the decoder cannot be asked: decode whole instead.
    let want_w = u16::try_from((f64::from(info.width) * scale).ceil() as u64).ok()?;
    let want_h = u16::try_from((f64::from(info.height) * scale).ceil() as u64).ok()?;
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
        imageops::resize(&image, scaled_w, scaled_h, FilterType::Triangle)
    };
    let x = (scaled_w - width) / 2;
    let y = (scaled_h - height) / 2;
    imageops::crop_imm(&scaled, x, y, width, height).to_image()
}
