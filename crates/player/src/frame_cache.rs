//! The Frame Cache: a Background video turned, once, into ready-to-send JPEG
//! frames at the LCD's frame size, so playback never decodes the video again.
//!
//! A cache is one folder under the cache root, named by Theme, media hash,
//! geometry and rate, holding `frames.bin` (the JPEGs back to back) and
//! `index.bin` (rate, count, offsets). It is built in a `.tmp` folder and
//! renamed when whole, so a crash never leaves a half cache that looks done.
//! Its use time, for LRU eviction, is the modified time of `index.bin`.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use crate::{encode_jpeg, PlayerError, Rotation};

const MAGIC: &[u8; 6] = b"AIOFC1";
/// Bumped when frames would come out different for the same inputs.
const FORMAT: u32 = 1;
pub const DEFAULT_FPS: u32 = 30;
pub const MAX_FPS: u32 = 60;
pub const DEFAULT_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const VENDOR_FFMPEG: &str = r"LOVINGCOOL MONITOR\resources\app.asar.unpacked\node_modules\@ffmpeg-installer\win32-x64\ffmpeg.exe";

/// `%LOCALAPPDATA%\AIOScreenLite\cache`.
pub fn default_cache_root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(Path::new(&base).join("AIOScreenLite").join("cache"))
}

/// Finds ffmpeg: the configured path, then `PATH`, then the copy `install.ps1`
/// puts beside our exe, then the Vendor App's. A configured path that does not exist is an error, not a fallback.
pub fn find_ffmpeg(configured: Option<&Path>) -> Result<PathBuf, PlayerError> {
    let (path_var, installed) = ffmpeg_places(crate::sysdirs::is_elevated());
    find_ffmpeg_in(configured, path_var, &installed)
}

/// The `PATH` to search for ffmpeg, and the installed copies: beside our exe,
/// then the Vendor App's. An elevated player never searches `PATH`: it holds
/// folders the user can write, so a planted `ffmpeg.exe` would run as
/// administrator. Whoever can write beside our exe can replace the exe itself,
/// and the Vendor App's copy is under Program Files, found from Windows rather
/// than `%ProgramFiles%`.
pub fn ffmpeg_places(elevated: bool) -> (Option<OsString>, Vec<PathBuf>) {
    let path_var = if elevated {
        None
    } else {
        std::env::var_os("PATH")
    };
    let ours = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("ffmpeg.exe"));
    let vendor = crate::sysdirs::program_files().join(VENDOR_FFMPEG);
    (path_var, ours.into_iter().chain([vendor]).collect())
}

/// [`find_ffmpeg`] with the search places given.
pub fn find_ffmpeg_in(
    configured: Option<&Path>,
    path_var: Option<OsString>,
    installed: &[PathBuf],
) -> Result<PathBuf, PlayerError> {
    if let Some(path) = configured {
        return if path.is_file() {
            Ok(path.to_owned())
        } else {
            Err(PlayerError::Media(format!(
                "ffmpeg not found at the configured path {}",
                path.display()
            )))
        };
    }
    let on_path = path_var
        .iter()
        .flat_map(std::env::split_paths)
        .find_map(|dir| {
            ["ffmpeg.exe", "ffmpeg"]
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| candidate.is_file())
        });
    on_path
        .or_else(|| installed.iter().find(|p| p.is_file()).cloned())
        .ok_or_else(|| {
            PlayerError::Media(
                "ffmpeg not found: video Backgrounds need it once, to build the Frame Cache. \
                 Run install.ps1 again to put it beside AIOScreenLite, or pass --ffmpeg <path> \
                 (PATH is searched only when not elevated)"
                    .to_owned(),
            )
        })
}

/// How far a Frame Cache build has got, read from another thread while the
/// build runs. The frame count of the video is known only once ffmpeg has
/// been asked its length, so a fraction can be missing at first.
#[derive(Debug, Default)]
pub struct BuildProgress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
    /// Nobody asks for the share built, so ffmpeg is not asked the length.
    unmeasured: bool,
}

impl BuildProgress {
    pub fn new() -> Self {
        Self::default()
    }

    /// For a build that may be cancelled and is not shown.
    pub(crate) fn unmeasured() -> Self {
        Self {
            unmeasured: true,
            ..Self::default()
        }
    }

    /// Asks the build to stop: it ends with an error at the next frame, and
    /// ffmpeg is killed.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Frames written so far.
    pub fn frames_done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// The share built, 0 to 1, or `None` while the length is unknown.
    pub fn fraction(&self) -> Option<f64> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| (self.frames_done() as f64 / total as f64).min(1.0))
    }
}

/// Everything that decides what a Frame Cache holds.
pub struct CacheRequest<'a> {
    pub theme_id: &'a str,
    pub video: &'a Path,
    /// The LCD's frame size.
    pub frame_size: (u32, u32),
    /// Where the video goes on the frame: x, y, width, height in pixels.
    /// May hang over the frame's edges; only the part on it is kept.
    pub area: (i64, i64, u32, u32),
    /// How the whole frame is turned, after the video is placed on it.
    pub rotation: Rotation,
    pub fps: u32,
    pub max_frame_bytes: usize,
}

/// The cache root with its size cap.
pub struct FrameCacheStore {
    root: PathBuf,
    limit_bytes: u64,
}

impl FrameCacheStore {
    pub fn new(root: impl Into<PathBuf>, limit_bytes: u64) -> Self {
        Self {
            root: root.into(),
            limit_bytes,
        }
    }

    /// The cache for `request`: reused when built, else built with the ffmpeg
    /// `ffmpeg` finds (only then is it needed).
    /// Afterwards the oldest-used other caches go until the cap holds.
    pub fn ensure(
        &self,
        ffmpeg: impl FnOnce() -> Result<PathBuf, PlayerError>,
        request: &CacheRequest,
    ) -> Result<FrameCache, PlayerError> {
        self.ensure_reporting(ffmpeg, request, None)
    }

    /// [`ensure`](Self::ensure), telling `progress` how far a build gets.
    pub fn ensure_reporting(
        &self,
        ffmpeg: impl FnOnce() -> Result<PathBuf, PlayerError>,
        request: &CacheRequest,
        progress: Option<&BuildProgress>,
    ) -> Result<FrameCache, PlayerError> {
        let key = cache_key(request)?;
        let dir = self.root.join(&key);
        if !dir.join("index.bin").is_file() {
            // A second build of this cache in this process waits for the
            // first, then finds it built.
            let _turn = BuildTurn::take(&dir);
            if !dir.join("index.bin").is_file() {
                self.build(&ffmpeg()?, request, &dir, progress)?;
            }
        }
        let cache = FrameCache::open(&dir)?;
        touch(&dir.join("index.bin"));
        self.evict(Some(&dir));
        Ok(cache)
    }

    fn build(
        &self,
        ffmpeg: &Path,
        request: &CacheRequest,
        dir: &Path,
        progress: Option<&BuildProgress>,
    ) -> Result<(), PlayerError> {
        let tmp = build_dir(dir);
        let _ = fs::remove_dir_all(&tmp);
        if progress.is_some_and(BuildProgress::is_cancelled) {
            return Err(media("the build was cancelled".to_owned()));
        }
        let mut writer = FrameCacheWriter::create(&tmp, request.fps)?;
        if let Some(progress) = progress.filter(|p| !p.unmeasured) {
            progress.done.store(0, Ordering::Relaxed);
            let frames = probe_frames(ffmpeg, request.video, request.fps);
            progress.total.store(frames.unwrap_or(0), Ordering::Relaxed);
            if progress.is_cancelled() {
                let _ = fs::remove_dir_all(&tmp);
                return Err(media("the build was cancelled".to_owned()));
            }
        }
        let decoded = run_ffmpeg(ffmpeg, request, |jpeg| {
            if progress.is_some_and(BuildProgress::is_cancelled) {
                return Err(media("the build was cancelled".to_owned()));
            }
            let pushed = if jpeg.len() <= request.max_frame_bytes {
                writer.push(jpeg)
            } else {
                let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
                    .map_err(|e| {
                        media(format!("ffmpeg wrote a frame that does not decode: {e}"))
                    })?;
                writer.push(&encode_jpeg(&image.to_rgb8(), request.max_frame_bytes)?)
            };
            if let Some(progress) = progress {
                progress.done.fetch_add(1, Ordering::Relaxed);
            }
            pushed
        });
        if let Err(err) = decoded.and_then(|()| writer.finish()) {
            let _ = fs::remove_dir_all(&tmp);
            return Err(err);
        }
        match fs::rename(&tmp, dir) {
            Ok(()) => Ok(()),
            // Another process built the same cache first: theirs is as good.
            Err(_) if dir.join("index.bin").is_file() => {
                let _ = fs::remove_dir_all(&tmp);
                Ok(())
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&tmp);
                Err(media(format!("cannot finish the Frame Cache: {e}")))
            }
        }
    }

    /// Deletes least recently used caches until the rest fit the cap.
    /// `protect` and the caches held ([`CacheHold`]) are never deleted, even
    /// over the cap.
    pub fn evict(&self, protect: Option<&Path>) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        let mut caches = Vec::new();
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let index = path.join("index.bin");
            match fs::metadata(&index).and_then(|m| m.modified()) {
                Ok(used) => caches.push((used, dir_size(&path), path)),
                // A build that died: nobody is writing it an hour on.
                Err(_) if is_stale(&path) => {
                    let _ = fs::remove_dir_all(&path);
                }
                Err(_) => {}
            }
        }
        let mut total: u64 = caches.iter().map(|c| c.1).sum();
        caches.sort();
        for (_, size, path) in caches {
            if total <= self.limit_bytes {
                break;
            }
            if Some(path.as_path()) == protect || CacheHold::is_held(&path) {
                continue;
            }
            if fs::remove_dir_all(&path).is_ok() {
                total -= size;
            }
        }
    }
}

/// The right to build one cache in this process. Two builds of a cache
/// share its build folder ([`build_dir`] tells processes apart, not threads),
/// so a build waits while another thread builds the same cache.
struct BuildTurn(PathBuf);

static BUILDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static BUILT: Condvar = Condvar::new();

impl BuildTurn {
    fn take(dir: &Path) -> Self {
        let mut building = BUILDING.lock().unwrap();
        while building.iter().any(|d| d == dir) {
            building = BUILT.wait(building).unwrap();
        }
        building.push(dir.to_owned());
        Self(dir.to_owned())
    }
}

impl Drop for BuildTurn {
    fn drop(&mut self) {
        let mut building = BUILDING.lock().unwrap();
        building.retain(|d| *d != self.0);
        BUILT.notify_all();
    }
}

/// Keeps a Frame Cache from eviction while it lives. Each LCD's player evicts
/// after a load, and must not take what another LCD plays.
#[derive(Clone)]
pub struct CacheHold(#[allow(dead_code)] Arc<Held>);

struct Held(PathBuf);

static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

impl CacheHold {
    fn new(dir: &Path) -> Self {
        HELD.lock().unwrap().push(dir.to_owned());
        Self(Arc::new(Held(dir.to_owned())))
    }

    fn is_held(dir: &Path) -> bool {
        HELD.lock().unwrap().iter().any(|held| held == dir)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut held = HELD.lock().unwrap();
        if let Some(at) = held.iter().position(|dir| *dir == self.0) {
            held.swap_remove(at);
        }
    }
}

/// Where the cache `dir` is built: its whole name (keys hold dots, so no
/// extension is swapped) plus this process's id, so two processes building
/// at once never share or delete each other's half-written frames.
pub fn build_dir(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_owned();
    name.push(format!(".tmp-{}", std::process::id()));
    dir.with_file_name(name)
}

/// A build nobody has written to for an hour: `frames.bin` grows while a
/// build runs (its folder's time does not change), so it is judged by that.
fn is_stale(path: &Path) -> bool {
    let frames = path.join("frames.bin");
    let written = if frames.is_file() {
        frames
    } else {
        path.to_owned()
    };
    fs::metadata(written)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > Duration::from_secs(3600))
}

fn dir_size(path: &Path) -> u64 {
    fs::read_dir(path)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Marks `path` as used now.
fn touch(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn media(why: String) -> PlayerError {
    PlayerError::Media(why)
}

fn cache_key(request: &CacheRequest) -> Result<String, PlayerError> {
    let hash = media_hash(request.video)?;
    let theme: String = request
        .theme_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let (fw, fh) = request.frame_size;
    let (x, y, w, h) = request.area;
    // Named only when there is one, so upright caches keep their names.
    let turned = if request.rotation.is_none() {
        String::new()
    } else {
        format!("-r{}", request.rotation.degrees())
    };
    Ok(format!(
        "{theme}-{hash:016x}-{fw}x{fh}-at{x}.{y}.{w}.{h}{turned}-{}fps-{}k-v{FORMAT}",
        request.fps,
        request.max_frame_bytes / 1024
    ))
}

/// [`hash_file`], remembered per path, size and modified time: leaving
/// Stopped reloads the Background, and re-reading a video of hundreds of MB
/// each time would cost a CPU and disk spike for nothing.
pub fn media_hash(path: &Path) -> Result<u64, PlayerError> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Seen = HashMap<(PathBuf, u64, Option<SystemTime>), u64>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let meta =
        fs::metadata(path).map_err(|e| media(format!("cannot read {}: {e}", path.display())))?;
    let id = (path.to_owned(), meta.len(), meta.modified().ok());
    if let Some(hash) = SEEN.lock().unwrap().as_ref().and_then(|s| s.get(&id)) {
        return Ok(*hash);
    }
    let hash = hash_file(path)?;
    SEEN.lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .insert(id, hash);
    Ok(hash)
}

/// FNV-1a over the file: a stable name for the media, not a security hash.
fn hash_file(path: &Path) -> Result<u64, PlayerError> {
    let fail = |e: std::io::Error| media(format!("cannot read {}: {e}", path.display()));
    let mut file = File::open(path).map_err(fail)?;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(fail)?;
        if n == 0 {
            return Ok(hash);
        }
        for &byte in &buf[..n] {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// A command that runs `ffmpeg` without a console window. The tray app has no
/// console, so Windows would otherwise open one for each run.
pub(crate) fn ffmpeg_command(ffmpeg: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// How many frames `fps` makes of the video, from the length ffmpeg prints
/// when it opens the file. `None` when it cannot say.
fn probe_frames(ffmpeg: &Path, video: &Path, fps: u32) -> Option<u64> {
    let out = ffmpeg_command(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(video)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stderr);
    let rest = text.split("Duration:").nth(1)?.trim_start();
    let clock = rest.split(',').next()?.trim();
    let mut parts = clock.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    let length = hours * 3600.0 + minutes * 60.0 + seconds;
    (length > 0.0).then(|| (length * f64::from(fps)).ceil() as u64)
}

/// Runs ffmpeg and hands each JPEG it writes to `sink`.
fn run_ffmpeg(
    ffmpeg: &Path,
    request: &CacheRequest,
    mut sink: impl FnMut(&[u8]) -> Result<(), PlayerError>,
) -> Result<(), PlayerError> {
    let (fw, fh) = request.frame_size;
    let (x, y, w, h) = request.area;
    let (vx, vy) = (x.max(0), y.max(0));
    let visible_w = (x + i64::from(w)).min(i64::from(fw)) - vx;
    let visible_h = (y + i64::from(h)).min(i64::from(fh)) - vy;
    if visible_w <= 0 || visible_h <= 0 {
        return Err(media("the Background lies outside the LCD".to_owned()));
    }
    let mut filter = format!(
        "fps={},scale={w}:{h}:force_original_aspect_ratio=increase:flags=bicubic,crop={w}:{h}",
        request.fps
    );
    if (visible_w, visible_h) != (i64::from(w), i64::from(h)) {
        filter.push_str(&format!(
            ",crop={visible_w}:{visible_h}:{}:{}",
            vx - x,
            vy - y
        ));
    }
    if (vx, vy, visible_w, visible_h) != (0, 0, i64::from(fw), i64::from(fh)) {
        filter.push_str(&format!(",pad={fw}:{fh}:{vx}:{vy}:black"));
    }
    if !request.rotation.is_none() {
        let degrees = request.rotation.degrees();
        filter.push_str(&format!(",rotate={degrees}*PI/180:c=black"));
    }
    let mut child = ffmpeg_command(ffmpeg)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(request.video)
        .args(["-an", "-sn", "-vf", &filter])
        .args(["-fflags", "+bitexact", "-flags:v", "+bitexact"])
        .args(["-c:v", "mjpeg", "-pix_fmt", "yuvj420p", "-q:v", "3"])
        .args(["-f", "image2pipe", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| media(format!("cannot run ffmpeg at {}: {e}", ffmpeg.display())))?;
    let mut stderr = child.stderr.take().expect("piped");
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut stdout = child.stdout.take().expect("piped");
    let streamed = split_jpegs(&mut stdout, &mut sink);
    if streamed.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let errors = errors.join().unwrap_or_default();
    streamed?;
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(media(format!(
            "ffmpeg could not convert {}: {}",
            request.video.display(),
            errors.trim()
        ))),
    }
}

/// Cuts a concatenated JPEG stream at each end-of-image marker. Inside the
/// image data every 0xFF is followed by 0x00, so `FF D9` only ends an image.
fn split_jpegs(
    reader: &mut impl Read,
    sink: &mut impl FnMut(&[u8]) -> Result<(), PlayerError>,
) -> Result<(), PlayerError> {
    let mut pending: Vec<u8> = Vec::new();
    let mut scanned = 0;
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|e| media(format!("cannot read ffmpeg's output: {e}")))?;
        if n == 0 {
            return Ok(());
        }
        pending.extend_from_slice(&chunk[..n]);
        let (mut start, mut from) = (0, scanned);
        while let Some(at) = pending[from..]
            .windows(2)
            .position(|pair| pair == [0xFF, 0xD9])
        {
            let end = from + at + 2;
            sink(&pending[start..end])?;
            start = end;
            from = end;
        }
        pending.drain(..start);
        scanned = pending.len().saturating_sub(1);
    }
}

/// Writes a Frame Cache folder. ffmpeg's output goes through it, and tests
/// use it to make small caches by hand.
pub struct FrameCacheWriter {
    dir: PathBuf,
    fps: u32,
    frames: BufWriter<File>,
    offsets: Vec<u64>,
}

impl FrameCacheWriter {
    pub fn create(dir: &Path, fps: u32) -> Result<Self, PlayerError> {
        let io = |e: std::io::Error| media(format!("cannot write the Frame Cache: {e}"));
        fs::create_dir_all(dir).map_err(io)?;
        let frames = File::create(dir.join("frames.bin")).map_err(io)?;
        Ok(Self {
            dir: dir.to_owned(),
            fps,
            frames: BufWriter::new(frames),
            offsets: vec![0],
        })
    }

    pub fn push(&mut self, jpeg: &[u8]) -> Result<(), PlayerError> {
        self.frames
            .write_all(jpeg)
            .map_err(|e| media(format!("cannot write the Frame Cache: {e}")))?;
        let end = self.offsets.last().copied().unwrap_or(0) + jpeg.len() as u64;
        self.offsets.push(end);
        Ok(())
    }

    /// Writes the index last, which is what makes the cache count as built.
    pub fn finish(mut self) -> Result<(), PlayerError> {
        let io = |e: std::io::Error| media(format!("cannot write the Frame Cache: {e}"));
        self.frames.flush().map_err(io)?;
        let count = self.offsets.len() - 1;
        if count == 0 {
            return Err(media("the video produced no frames".to_owned()));
        }
        let mut index = Vec::new();
        index.extend_from_slice(MAGIC);
        index.extend_from_slice(&self.fps.to_le_bytes());
        index.extend_from_slice(&(count as u32).to_le_bytes());
        for offset in &self.offsets {
            index.extend_from_slice(&offset.to_le_bytes());
        }
        fs::write(self.dir.join("index.bin"), index).map_err(io)
    }
}

/// A built Frame Cache, open for reading.
pub struct FrameCache {
    file: File,
    fps: u32,
    offsets: Vec<u64>,
    hold: CacheHold,
}

impl FrameCache {
    pub fn open(dir: &Path) -> Result<Self, PlayerError> {
        let bad = |why: &str| media(format!("Frame Cache {} is damaged: {why}", dir.display()));
        let index = fs::read(dir.join("index.bin")).map_err(|e| bad(&e.to_string()))?;
        let word = |at: usize| {
            index
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        if index.get(..6) != Some(MAGIC) {
            return Err(bad("unknown format"));
        }
        let (fps, count) = (
            word(6).ok_or_else(|| bad("short"))?,
            word(10).ok_or_else(|| bad("short"))? as usize,
        );
        let offsets: Vec<u64> = index
            .get(14..)
            .unwrap_or_default()
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect();
        if fps == 0 || count == 0 || offsets.len() != count + 1 {
            return Err(bad("index does not match"));
        }
        let file = File::open(dir.join("frames.bin")).map_err(|e| bad(&e.to_string()))?;
        Ok(Self {
            file,
            fps,
            offsets,
            hold: CacheHold::new(dir),
        })
    }

    pub fn hold(&self) -> CacheHold {
        self.hold.clone()
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// Reads frame `index` into `out`.
    pub fn read(&mut self, index: usize, out: &mut Vec<u8>) -> Result<(), PlayerError> {
        let (start, end) = (self.offsets[index], self.offsets[index + 1]);
        out.resize((end - start) as usize, 0);
        self.file
            .seek(SeekFrom::Start(start))
            .and_then(|_| self.file.read_exact(out))
            .map_err(|e| media(format!("cannot read the Frame Cache: {e}")))
    }
}
