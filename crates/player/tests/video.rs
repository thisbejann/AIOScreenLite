//! Video Backgrounds: the Frame Cache and playing from it. Integration tests
//! go through the player core seam with a fake LCD and clock. Regression
//! tests pin the cache build and its eviction. Those that need ffmpeg make
//! their own 2 s clip with it (the Vendor App's copy counts).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use aioscreen_player::fake::{FakeClock, FakeSensors};
use aioscreen_player::frame_cache::find_ffmpeg_in;
use aioscreen_player::{
    encode_jpeg, load_backdrop, load_scene, media_size, Backdrop, CacheRequest, Clock, FrameCache,
    FrameCacheStore, FrameCacheWriter, LocalTime, NoSensors, Player, PlayerError, Rotation,
    StaticBackdrop, VideoBackdrop, VideoOptions,
};
use aioscreen_theme::{find, Library};
use common::*;
use image::{Rgb, RgbImage};

const SIZE: (u32, u32) = (1200, 540);
const LIMIT: usize = 150 * 1024;

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aioscreen-video-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> FakeClock {
    FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 58, 30))
}

fn solid(color: [u8; 3]) -> Vec<u8> {
    encode_jpeg(&RgbImage::from_pixel(SIZE.0, SIZE.1, Rgb(color)), LIMIT).unwrap()
}

/// A cache of solid red, green and blue frames at `fps`, made without ffmpeg.
fn rgb_cache(dir: &Path, fps: u32) -> FrameCache {
    let mut writer = FrameCacheWriter::create(dir, fps).unwrap();
    for color in [[255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        writer.push(&solid(color)).unwrap();
    }
    writer.finish().unwrap();
    FrameCache::open(dir).unwrap()
}

fn ffmpeg() -> PathBuf {
    // PATH on purpose: CI runs elevated, where the player itself skips PATH.
    let (_, installed) = aioscreen_player::frame_cache::ffmpeg_places(false);
    find_ffmpeg_in(None, std::env::var_os("PATH"), &installed)
        .expect("these tests need ffmpeg on PATH or the Vendor App installed")
}

/// A library whose only Theme is the fixture video Theme, with a 2 s clip.
fn video_library(scratch: &Scratch) -> Library {
    let root = scratch.path("library");
    let themes = root.join("themes");
    let video = root.join("media").join("video");
    fs::create_dir_all(&themes).unwrap();
    fs::create_dir_all(&video).unwrap();
    fs::copy(
        manifest("tests/fixtures/library/themes/30_2400_1080_VideoOnly.json"),
        themes.join("30_2400_1080_VideoOnly.json"),
    )
    .unwrap();
    let clip = video.join("ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=2:size=320x180:rate=10")
        .args(["-c:v", "mpeg4", "-pix_fmt", "yuv420p"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not make the fixture clip");
    Library::new(root)
}

fn options(scratch: &Scratch, fps: u32) -> VideoOptions {
    VideoOptions {
        rotation: Rotation::NONE,
        ffmpeg: Some(ffmpeg()),
        cache_root: scratch.path("cache"),
        cache_limit_bytes: 1 << 30,
        fps,
    }
}

/// The colour at the frame's centre, clear of the camera-hole margin.
fn centre(jpeg: &[u8]) -> [u8; 3] {
    let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    image.get_pixel(image.width() / 2, image.height() / 2).0
}

fn near(actual: [u8; 3], expected: [u8; 3]) -> bool {
    actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) < 40)
}

fn sent_frames(transport: &aioscreen_lcd::fake::FakeTransport) -> Vec<Vec<u8>> {
    sent(transport)
        .into_iter()
        .filter_map(|s| match s {
            Sent::Frame(jpeg) => Some(jpeg),
            _ => None,
        })
        .collect()
}

#[test]
fn frames_arrive_in_order_at_the_configured_rate_and_loop_seamlessly() {
    let scratch = Scratch::new();
    let backdrop = VideoBackdrop::new(rgb_cache(&scratch.path("cache"), 10)).unwrap();
    let theme = theme("WatchingUniverse");
    let mut player = Player::new(
        connected_lcd(),
        renderer(&theme),
        Box::new(backdrop),
        NoSensors,
        clock(),
    );
    // Three seconds at 10 fps: 30 frames, through the 3-frame loop ten times.
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(3))
        .unwrap();
    let (lcd, clock) = player.into_parts();
    assert_eq!(clock.monotonic(), Duration::from_secs(3), "no drift");
    let frames = sent_frames(&lcd.into_transport());
    assert_eq!(frames.len(), 30, "one frame per 100 ms");
    // At the default brightness the panel gets 80% of each colour, the
    // Vendor App's brightness ratio (issue #16).
    let colors = [[204, 0, 0], [0, 204, 0], [0, 0, 204]];
    for (n, jpeg) in frames.iter().enumerate() {
        assert!(
            near(centre(jpeg), colors[n % 3]),
            "frame {n} is out of order: {:?}",
            centre(jpeg)
        );
    }
}

#[test]
fn the_rate_is_the_caches_rate_up_to_thirty_frames_a_second() {
    let scratch = Scratch::new();
    let backdrop = VideoBackdrop::new(rgb_cache(&scratch.path("cache"), 30)).unwrap();
    let theme = theme("WatchingUniverse");
    let mut player = Player::new(
        connected_lcd(),
        renderer(&theme),
        Box::new(backdrop),
        NoSensors,
        clock(),
    );
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(2))
        .unwrap();
    let (lcd, _) = player.into_parts();
    assert_eq!(sent_frames(&lcd.into_transport()).len(), 60);
}

#[test]
fn a_cached_video_theme_plays_from_a_cache_built_once() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let themes = library.themes().unwrap();
    let theme = find(&themes, "1780640224000_ONCE").unwrap();
    let lcd = connected_lcd();
    let max = lcd.info().max_frame_bytes();
    let backdrop = load_backdrop(
        theme,
        &library,
        lcd.info().canvas_size(),
        max,
        &options(&scratch, 10),
    )
    .unwrap();
    let mut player = Player::new(
        lcd,
        renderer(theme),
        backdrop,
        FakeSensors::default(),
        clock(),
    );
    // The clip is 2 s at 10 fps: 20 frames, then it loops.
    player
        .run(|clock| clock.monotonic() < Duration::from_millis(2500))
        .unwrap();
    let (lcd, _) = player.into_parts();
    let frames = sent_frames(&lcd.into_transport());
    assert_eq!(frames.len(), 25);
    assert_ne!(frames[0], frames[1], "the picture moves");
    assert_eq!(
        frames[0], frames[20],
        "frame 20 is the loop's first frame again"
    );
    assert_eq!(frames[4], frames[24]);
    assert!(frames.iter().all(|f| f.len() <= max));
}

#[test]
fn building_a_frame_cache_is_deterministic_and_reused() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let video = library.media_path("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    let request = CacheRequest {
        rotation: Rotation::NONE,
        theme_id: "1780640224000_ONCE",
        video: &video,
        frame_size: SIZE,
        area: (0, 0, SIZE.0, SIZE.1),
        fps: 10,
        max_frame_bytes: LIMIT,
    };
    let build = |root: &str| {
        let store = FrameCacheStore::new(scratch.path(root), 1 << 30);
        let cache = store.ensure(|| Ok(ffmpeg()), &request).unwrap();
        assert_eq!(cache.len(), 20);
        let dir = fs::read_dir(scratch.path(root))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        (store, dir)
    };
    let (store, first) = build("one");
    let (_, second) = build("two");
    assert_eq!(first.file_name(), second.file_name(), "same key");
    for file in ["frames.bin", "index.bin"] {
        assert_eq!(
            fs::read(first.join(file)).unwrap(),
            fs::read(second.join(file)).unwrap(),
            "{file} differs between two builds"
        );
    }
    // A second request is a hit: the frames are not rewritten.
    let before = fs::metadata(first.join("frames.bin"))
        .unwrap()
        .modified()
        .unwrap();
    store.ensure(|| Ok(ffmpeg()), &request).unwrap();
    let after = fs::metadata(first.join("frames.bin"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(before, after);
    // The key follows the media, the rate and the frame budget.
    let other = CacheRequest { fps: 20, ..request };
    let cache = store.ensure(|| Ok(ffmpeg()), &other).unwrap();
    assert_eq!(cache.len(), 40);
    assert_eq!(fs::read_dir(scratch.path("one")).unwrap().count(), 2);
    // Every frame fits the LCD's budget and has the frame size.
    let mut cache = FrameCache::open(&first).unwrap();
    let mut jpeg = Vec::new();
    for n in 0..cache.len() {
        cache.read(n, &mut jpeg).unwrap();
        assert!(jpeg.len() <= LIMIT);
        let image = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((image.width(), image.height()), SIZE);
    }
}

#[test]
fn two_builds_of_one_cache_at_once_run_ffmpeg_once() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let video = library.media_path("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    let request = CacheRequest {
        rotation: Rotation::NONE,
        theme_id: "1780640224000_ONCE",
        video: &video,
        frame_size: SIZE,
        area: (0, 0, SIZE.0, SIZE.1),
        fps: 10,
        max_frame_bytes: LIMIT,
    };
    let store = FrameCacheStore::new(scratch.path("cache"), 1 << 30);
    let runs = AtomicU32::new(0);
    // As a Theme saved twice during its first build asks for it twice.
    std::thread::scope(|scope| {
        let builds: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    store.ensure(
                        || {
                            runs.fetch_add(1, Ordering::SeqCst);
                            Ok(ffmpeg())
                        },
                        &request,
                    )
                })
            })
            .collect();
        for build in builds {
            assert_eq!(build.join().unwrap().unwrap().len(), 20);
        }
    });
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the second build reused the first"
    );
}

#[test]
fn eviction_drops_the_least_recently_used_caches_past_the_cap() {
    let scratch = Scratch::new();
    let root = scratch.path("cache");
    let mut size = 0;
    for (name, age_s) in [("a", 300), ("b", 100), ("c", 200), ("d", 50)] {
        let dir = root.join(name);
        rgb_cache(&dir, 10);
        size = dir_bytes(&dir);
        // Used `age_s` seconds ago.
        let used = SystemTime::now() - Duration::from_secs(age_s);
        let file = fs::OpenOptions::new()
            .write(true)
            .open(dir.join("index.bin"))
            .unwrap();
        file.set_modified(used).unwrap();
    }
    let exists = |name: &str| root.join(name).is_dir();
    // Room for two and a half: the two oldest-used (a at 300 s, c at 200 s) go.
    let store = FrameCacheStore::new(&root, size * 5 / 2);
    store.evict(None);
    assert!(!exists("a") && !exists("c"), "oldest used must go first");
    assert!(exists("b") && exists("d"));
    // Under the cap nothing more goes.
    store.evict(None);
    assert!(exists("b") && exists("d"));
    // A cap below one cache still keeps the one in use.
    let store = FrameCacheStore::new(&root, 1);
    store.evict(Some(&root.join("b")));
    assert!(exists("b") && !exists("d"));
}

#[test]
fn eviction_never_takes_a_cache_an_lcd_is_playing() {
    let scratch = Scratch::new();
    let root = scratch.path("cache");
    for name in ["fan", "aio", "idle"] {
        rgb_cache(&root.join(name), 10);
    }
    let exists = |name: &str| root.join(name).is_dir();
    let backdrop = VideoBackdrop::new(FrameCache::open(&root.join("fan")).unwrap()).unwrap();
    // A Stop drops the Background; the hold stays with what reloads it.
    let hold = backdrop.cache_hold();
    drop(backdrop);
    let store = FrameCacheStore::new(&root, 1);
    store.evict(Some(&root.join("aio")));
    assert!(exists("fan") && exists("aio"), "both LCDs keep theirs");
    assert!(!exists("idle"));
    drop(hold);
    store.evict(Some(&root.join("aio")));
    assert!(!exists("fan"), "nobody plays it any more");
}

fn dir_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum()
}

#[test]
fn a_missing_ffmpeg_is_a_clear_error_not_a_crash() {
    let nowhere = Some(std::ffi::OsString::from(""));
    let err = find_ffmpeg_in(None, nowhere.clone(), &[]).unwrap_err();
    assert!(matches!(err, PlayerError::Media(_)));
    assert!(err.to_string().contains("ffmpeg not found"), "{err}");
    assert!(err.to_string().contains("--ffmpeg"), "{err}");

    let err = find_ffmpeg_in(Some(Path::new("Z:/no/ffmpeg.exe")), nowhere, &[]).unwrap_err();
    assert!(err.to_string().contains("Z:/no/ffmpeg.exe"), "{err}");
}

#[test]
fn the_copy_beside_the_player_is_enough_without_the_vendor_app() {
    let scratch = Scratch::new();
    let (ours, vendor) = (scratch.path("ours.exe"), scratch.path("vendor.exe"));
    let installed = [ours.clone(), vendor.clone()];
    fs::write(&vendor, "").unwrap();
    assert_eq!(find_ffmpeg_in(None, None, &installed).unwrap(), vendor);
    fs::write(&ours, "").unwrap();
    assert_eq!(find_ffmpeg_in(None, None, &installed).unwrap(), ours);
    fs::remove_file(&vendor).unwrap();
    assert_eq!(find_ffmpeg_in(None, None, &installed).unwrap(), ours);
}

#[test]
fn a_video_theme_with_no_usable_ffmpeg_fails_before_playing() {
    let scratch = Scratch::new();
    // The video file need not exist for the missing-media message, but the
    // ffmpeg message must come for a Theme whose video is there.
    let library = video_library(&scratch);
    let themes = library.themes().unwrap();
    let theme = find(&themes, "1780640224000_ONCE").unwrap();
    let mut video = options(&scratch, 10);
    video.ffmpeg = Some(scratch.path("no-such-ffmpeg.exe"));
    let err = load_backdrop(theme, &library, SIZE, LIMIT, &video)
        .err()
        .unwrap();
    assert!(err.to_string().contains("ffmpeg not found"), "{err}");

    // Something that exists but is not ffmpeg: the run fails, cleanly.
    let fake = scratch.path("not-ffmpeg.exe");
    fs::write(&fake, "not a program").unwrap();
    video.ffmpeg = Some(fake);
    let err = load_backdrop(theme, &library, SIZE, LIMIT, &video)
        .err()
        .unwrap();
    assert!(err.to_string().contains("cannot run ffmpeg"), "{err}");
    assert_eq!(
        fs::read_dir(scratch.path("cache")).map_or(0, Iterator::count),
        0,
        "a failed build leaves nothing behind"
    );
}

#[test]
fn next_change_lands_on_the_next_frame_boundary() {
    let scratch = Scratch::new();
    let backdrop = VideoBackdrop::new(rgb_cache(&scratch.path("cache"), 30)).unwrap();
    let wait = backdrop.next_change(Duration::from_millis(10)).unwrap();
    assert_eq!(wait, Duration::from_nanos(33_333_334 - 10_000_000));
    let mut backdrop = backdrop;
    let (_, before) = backdrop.frame(Duration::from_millis(10));
    let (_, after) = backdrop.frame(Duration::from_millis(10) + wait);
    assert_eq!(after, before + 1);
}

/// Issue #51: a GIF at 20 fps cached at 30 repeats every third frame. A
/// repeat is the same picture, so it keeps its number and the player does
/// not draw and encode it again.
#[test]
fn a_repeated_frame_keeps_its_number() {
    let scratch = Scratch::new();
    let dir = scratch.path("cache");
    let mut writer = FrameCacheWriter::create(&dir, 10).unwrap();
    for color in [[255, 0, 0], [255, 0, 0], [0, 255, 0]] {
        writer.push(&solid(color)).unwrap();
    }
    writer.finish().unwrap();
    let mut backdrop = VideoBackdrop::new(FrameCache::open(&dir).unwrap()).unwrap();
    let mut id = |ms| backdrop.frame(Duration::from_millis(ms)).1;
    let (red, again, green, wrapped) = (id(0), id(100), id(200), id(300));
    assert_eq!(red, again, "a repeat is the same picture");
    assert_ne!(again, green);
    assert_ne!(green, wrapped, "the loop wraps back to red");
    assert!(near(
        backdrop
            .frame(Duration::from_millis(300))
            .0
            .get_pixel(0, 0)
            .0,
        [255, 0, 0]
    ));
}

#[test]
fn a_built_cache_plays_without_ffmpeg() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let themes = library.themes().unwrap();
    let theme = find(&themes, "1780640224000_ONCE").unwrap();
    let mut video = options(&scratch, 10);
    load_backdrop(theme, &library, SIZE, LIMIT, &video).unwrap();
    video.ffmpeg = Some(scratch.path("gone.exe"));
    load_backdrop(theme, &library, SIZE, LIMIT, &video).expect("ffmpeg is only needed to build");
}

#[test]
fn a_background_hanging_off_the_frame_keeps_only_its_visible_part() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let video = library.media_path("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    // A box twice the frame's width, shifted left by half the frame.
    let request = CacheRequest {
        rotation: Rotation::NONE,
        theme_id: "off",
        video: &video,
        frame_size: SIZE,
        area: (-600, 0, 2400, 540),
        fps: 10,
        max_frame_bytes: LIMIT,
    };
    let store = FrameCacheStore::new(scratch.path("cache"), 1 << 30);
    let mut cache = store.ensure(|| Ok(ffmpeg()), &request).unwrap();
    let mut jpeg = Vec::new();
    cache.read(0, &mut jpeg).unwrap();
    let image = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((image.width(), image.height()), SIZE);
}

#[test]
fn a_video_themes_crop_window_fills_the_frame_like_a_pictures() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let themes = library.themes().unwrap();
    let mut theme = find(&themes, "1780640224000_ONCE").unwrap().clone();
    // The middle half of the video's width, all of its height: scaled so
    // that half fills the frame, the video is twice the frame's width and
    // starts a quarter of it to the left (issue #16, PR #17 review).
    theme.background.placement = aioscreen_theme::Placement {
        x: 25.0,
        y: 0.0,
        width: 50.0,
        height: 100.0,
    };
    load_backdrop(&theme, &library, SIZE, LIMIT, &options(&scratch, 10)).unwrap();
    let built: Vec<String> = fs::read_dir(scratch.path("cache"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        built
            .iter()
            .any(|name| name.contains("-at-600.0.2400.540-")),
        "{built:?}"
    );
}

/// Sets a file's or a folder's modified time.
fn set_modified(path: &Path, when: SystemTime) {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

#[test]
fn an_unchanged_video_is_not_read_again_to_name_its_cache() {
    use aioscreen_player::frame_cache::media_hash;
    let scratch = Scratch::new();
    let video = scratch.path("clip.mp4");
    fs::write(&video, vec![1u8; 1 << 20]).unwrap();
    let when = SystemTime::now() - Duration::from_secs(60);
    set_modified(&video, when);
    let first = media_hash(&video).unwrap();
    // Same size and time but other bytes: a re-read would hash differently.
    fs::write(&video, vec![2u8; 1 << 20]).unwrap();
    set_modified(&video, when);
    assert_eq!(
        media_hash(&video).unwrap(),
        first,
        "remembered, not re-read"
    );
    // A file that changed (its time moved) is read again.
    set_modified(&video, when + Duration::from_secs(10));
    assert_ne!(media_hash(&video).unwrap(), first);
}

#[test]
fn builds_of_keys_that_differ_after_a_dot_never_share_a_folder() {
    use aioscreen_player::frame_cache::build_dir;
    let root = Path::new("cache");
    let a = build_dir(&root.join("t-0123-1200x540-at0.0.1200.540-30fps-120k-v1"));
    let b = build_dir(&root.join("t-0123-1200x540-at0.0.1200.540-60fps-120k-v1"));
    assert_ne!(a, b);
    let pid = std::process::id().to_string();
    assert!(
        a.to_string_lossy().ends_with(&format!(".tmp-{pid}")),
        "{a:?}"
    );
}

#[test]
fn a_long_build_still_writing_is_not_evicted_as_stale() {
    let scratch = Scratch::new();
    let root = scratch.path("cache");
    let building = root.join("t-0123-at0.0.1200.540-30fps.tmp-999999");
    fs::create_dir_all(&building).unwrap();
    fs::write(building.join("frames.bin"), b"still growing").unwrap();
    // The folder was made two hours ago; its frames were written just now.
    set_modified(&building, SystemTime::now() - Duration::from_secs(7200));
    FrameCacheStore::new(&root, 1).evict(None);
    assert!(building.is_dir(), "a build that is still writing stays");
    // Nothing written for two hours: a build that died, and it goes.
    set_modified(
        &building.join("frames.bin"),
        SystemTime::now() - Duration::from_secs(7200),
    );
    FrameCacheStore::new(&root, 1).evict(None);
    assert!(!building.exists(), "a dead build is cleaned up");
}

/// A library whose only Theme has a GIF Background, as the Vendor App saves
/// one ("Ichigo"): 1 s of ffmpeg's test pattern at 10 frames a second.
fn gif_library(scratch: &Scratch) -> Library {
    let root = scratch.path("library");
    let themes = root.join("themes");
    let image = root.join("media").join("image");
    fs::create_dir_all(&themes).unwrap();
    fs::create_dir_all(&image).unwrap();
    fs::write(
        themes.join("17_2400_1080_Ichigo_1794659020000_NZUZ.json"),
        r#"{
          "deviceWidth": 2400, "deviceHeight": 1080, "title": "1794659020000",
          "bgConfig": { "unit": "%", "x": 0, "y": 0,
            "src": "media/image/ht_moving.gif", "width": 100, "height": 100 },
          "bgMedia": ["media/image/ht_moving.gif"],
          "id": "1794659020000_NZUZ", "label": "Ichigo"
        }"#,
    )
    .unwrap();
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc=duration=1:size=320x144:rate=10")
        .arg(image.join("ht_moving.gif"))
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not make the fixture GIF");
    Library::new(root)
}

#[test]
fn a_gif_background_animates_like_a_video() {
    let scratch = Scratch::new();
    let library = gif_library(&scratch);
    let themes = library.themes().unwrap();
    let theme = find(&themes, "1794659020000_NZUZ").unwrap();
    let lcd = connected_lcd();
    let max = lcd.info().max_frame_bytes();
    let backdrop = load_backdrop(
        theme,
        &library,
        lcd.info().canvas_size(),
        max,
        &options(&scratch, 10),
    )
    .unwrap();
    let mut player = Player::new(lcd, renderer(theme), backdrop, NoSensors, clock());
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(1))
        .unwrap();
    let (lcd, _) = player.into_parts();
    let frames = sent_frames(&lcd.into_transport());
    assert_eq!(frames.len(), 10, "one frame per 100 ms");
    let distinct: std::collections::HashSet<_> = frames.iter().collect();
    assert_eq!(distinct.len(), 10, "every GIF frame is a new picture");
}

#[test]
fn a_one_frame_gif_stays_still_and_never_wakes_the_player() {
    let scratch = Scratch::new();
    let themes = library().themes().unwrap();
    let theme = find(&themes, "WatchingUniverse").unwrap();
    let backdrop = load_backdrop(theme, &library(), SIZE, LIMIT, &options(&scratch, 30)).unwrap();
    assert_eq!(backdrop.next_change(Duration::ZERO), None);
}

#[test]
fn a_gif_without_ffmpeg_shows_its_first_frame_instead_of_failing() {
    let scratch = Scratch::new();
    let themes = library().themes().unwrap();
    let theme = find(&themes, "WatchingUniverse").unwrap();
    let mut video = options(&scratch, 30);
    video.ffmpeg = Some(scratch.path("no-such-ffmpeg.exe"));
    let mut backdrop = load_backdrop(theme, &library(), SIZE, LIMIT, &video).unwrap();
    let still = load_scene(theme, &library(), SIZE).unwrap().0;
    assert_eq!(backdrop.frame(Duration::ZERO).0, &still);
    assert_eq!(backdrop.next_change(Duration::ZERO), None);
}

#[test]
fn a_build_reports_how_far_it_has_got() {
    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let video = library.media_path("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    let request = CacheRequest {
        rotation: Rotation::NONE,
        theme_id: "1780640224000_ONCE",
        video: &video,
        frame_size: SIZE,
        area: (0, 0, SIZE.0, SIZE.1),
        fps: 10,
        max_frame_bytes: LIMIT,
    };
    let progress = aioscreen_player::BuildProgress::new();
    assert_eq!(progress.fraction(), None, "nothing is known before a build");
    let store = FrameCacheStore::new(scratch.path("cache"), 1 << 30);
    let cache = store
        .ensure_reporting(|| Ok(ffmpeg()), &request, Some(&progress))
        .unwrap();
    // The clip is 2 s at 10 fps.
    assert_eq!(cache.len(), 20);
    assert_eq!(progress.frames_done(), 20);
    assert_eq!(progress.fraction(), Some(1.0));
}

/// Issue #30: a previewed video Background builds its Frame Cache on a
/// thread of its own, the previous frame keeps going meanwhile, and the
/// preview switches when it is ready.
#[test]
fn a_previewed_video_builds_its_cache_aside_and_switches_when_it_is_ready() {
    use aioscreen_player::{PreviewHost, PreviewPhase, Settings};
    use aioscreen_theme::ThemeDocument;

    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let document = ThemeDocument::open(
        library
            .theme_file("1780640224000_ONCE")
            .expect("the video Theme"),
    )
    .unwrap();
    let before = theme("Space");
    let lcd = connected_lcd();
    let backdrop = load_scene(&before, &common::library(), lcd.info().canvas_size()).unwrap();
    let settings = Settings {
        fps: 10,
        ..Settings::default()
    };
    let mut player = Player::new(
        lcd,
        renderer(&before),
        Box::new(backdrop),
        NoSensors,
        clock(),
    )
    .with_settings(settings)
    .with_preview_host(PreviewHost {
        rotation: Rotation::NONE,
        library,
        ffmpeg: Some(ffmpeg()),
        cache_root: scratch.path("cache"),
        font_dirs: Some(vec![manifest("tests/fixtures/fonts")]),
    });
    player.tick().unwrap();
    player.preview(document.theme().clone());
    let mut steps = 0;

    let mut building = 0;
    let mut slowest = Duration::ZERO;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let began = std::time::Instant::now();
        player.step().unwrap();
        steps += 1;
        slowest = slowest.max(began.elapsed());
        match player.preview_status().expect("previewing").phase {
            PreviewPhase::Building(_) => building += 1,
            PreviewPhase::Showing => break,
            PreviewPhase::Failed(why) => panic!("the preview failed: {why}"),
            PreviewPhase::Pending => {}
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the build never ended"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(building > 0, "the build was reported while it ran");
    assert!(
        slowest < Duration::from_secs(1),
        "a tick waited {slowest:?} for the build"
    );
    // Every tick of the build sent the LCD something, and the video plays after.
    player.step().unwrap();
    assert_eq!(
        player.playback_state(),
        aioscreen_player::PlaybackState::Playing
    );
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert!(
        frames(&sent) > steps,
        "{} frames for {steps} ticks",
        frames(&sent)
    );
}

/// A preview-capable player of "Space" whose host library is `library`.
fn previewing_player(
    scratch: &Scratch,
    library: Library,
    ffmpeg: PathBuf,
) -> Player<aioscreen_lcd::fake::FakeTransport, NoSensors, FakeClock> {
    use aioscreen_player::{PreviewHost, Settings};
    let before = theme("Space");
    let lcd = connected_lcd();
    let backdrop = load_scene(&before, &common::library(), lcd.info().canvas_size()).unwrap();
    let settings = Settings {
        fps: 10,
        ..Settings::default()
    };
    Player::new(
        lcd,
        renderer(&before),
        Box::new(backdrop),
        NoSensors,
        clock(),
    )
    .with_settings(settings)
    .with_preview_host(PreviewHost {
        rotation: Rotation::NONE,
        library,
        ffmpeg: Some(ffmpeg),
        cache_root: scratch.path("cache"),
        font_dirs: Some(vec![manifest("tests/fixtures/fonts")]),
    })
}

#[test]
fn a_video_that_cannot_be_built_is_not_tried_again_until_the_background_changes() {
    use aioscreen_player::PreviewPhase;
    use aioscreen_theme::ThemeDocument;

    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let document = ThemeDocument::open(library.theme_file("1780640224000_ONCE").unwrap()).unwrap();
    let mut player = previewing_player(&scratch, library, scratch.path("no-such-ffmpeg.exe"));
    player.tick().unwrap();
    player.preview(document.theme().clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !matches!(
        player.preview_status().unwrap().phase,
        PreviewPhase::Failed(_)
    ) {
        player.step().unwrap();
        assert!(std::time::Instant::now() < deadline, "it never failed");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Each further edit of the same Background leaves the failure up and
    // starts no new build.
    for _ in 0..10 {
        player.preview(document.theme().clone());
        player.step().unwrap();
        let phase = player.preview_status().unwrap().phase;
        assert!(matches!(phase, PreviewPhase::Failed(_)), "{phase:?}");
    }
}

#[test]
fn going_back_to_the_shown_background_drops_the_build_that_was_for_another() {
    use aioscreen_player::PreviewPhase;
    use aioscreen_theme::ThemeDocument;

    let scratch = Scratch::new();
    let library = video_library(&scratch);
    // The Space Theme and its picture join the library next to the video.
    let from = common::library();
    for sub in ["themes", "media/image"] {
        fs::create_dir_all(library.root().join(sub)).unwrap();
        for entry in fs::read_dir(from.root().join(sub)).unwrap() {
            let entry = entry.unwrap();
            let to = library.root().join(sub).join(entry.file_name());
            if !to.exists() {
                fs::copy(entry.path(), to).unwrap();
            }
        }
    }
    let video = ThemeDocument::open(library.theme_file("1780640224000_ONCE").unwrap()).unwrap();
    let space = ThemeDocument::open(library.theme_file("Space").unwrap()).unwrap();
    let mut player = previewing_player(&scratch, library, ffmpeg());
    player.tick().unwrap();
    // Show Space, ask for the video (its build starts), then ask for Space again.
    player.preview(space.theme().clone());
    player.step().unwrap();
    player.preview(video.theme().clone());
    player.step().unwrap();
    assert!(matches!(
        player.preview_status().unwrap().phase,
        PreviewPhase::Building(_)
    ));
    player.preview(space.theme().clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while matches!(
        player.preview_status().unwrap().phase,
        PreviewPhase::Building(_)
    ) {
        player.step().unwrap();
        assert!(
            std::time::Instant::now() < deadline,
            "the build never ended"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..3 {
        player.step().unwrap();
    }
    let (lcd, _) = player.into_parts();
    let frames: Vec<_> = sent_frames(&lcd.into_transport())
        .iter()
        .map(|jpeg| {
            image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
                .unwrap()
                .to_rgb8()
        })
        .collect();
    let (first, last) = (frames.first().unwrap(), frames.last().unwrap());
    let total: u64 = first
        .as_raw()
        .iter()
        .zip(last.as_raw())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    assert!(
        (total as f64 / first.as_raw().len() as f64) < 1.0,
        "the LCD still shows Space, not the video the build was for"
    );
}

/// Adversarial review of #41: a settings save that changes the frame rate
/// while a preview builds its cache must not make the player thread build a
/// second cache itself.
#[test]
fn a_settings_change_during_a_preview_build_never_builds_on_the_player_thread() {
    use aioscreen_player::{PreviewPhase, SettingsFile};
    use aioscreen_theme::ThemeDocument;

    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let document = ThemeDocument::open(library.theme_file("1780640224000_ONCE").unwrap()).unwrap();
    let settings_path = scratch.path("settings.toml");
    fs::write(&settings_path, "fps = 10\n").unwrap();
    let mut player = previewing_player(&scratch, library, ffmpeg())
        .with_settings_file(SettingsFile::new(&settings_path));
    player.tick().unwrap();
    player.preview(document.theme().clone());
    player.step().unwrap();
    // The frame rate changes while the 10 fps cache builds.
    fs::write(&settings_path, "fps = 20\n").unwrap();
    player.reload_settings_soon();
    let mut slowest = Duration::ZERO;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let began = std::time::Instant::now();
        player.step().unwrap();
        slowest = slowest.max(began.elapsed());
        match player.preview_status().unwrap().phase {
            PreviewPhase::Showing => break,
            PreviewPhase::Failed(why) => panic!("the preview failed: {why}"),
            _ => {}
        }
        assert!(std::time::Instant::now() < deadline, "it never showed");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        slowest < Duration::from_secs(1),
        "a tick took {slowest:?}: the player thread built a cache"
    );
}

/// Adversarial review of #41: asking for another video's Background stops
/// the build of the one the document left, and Diag does not show the old
/// build's progress under the new document.
#[test]
fn switching_to_another_video_mid_build_stops_the_first_build() {
    use aioscreen_player::PreviewPhase;
    use aioscreen_theme::ThemeDocument;

    let scratch = Scratch::new();
    let library = video_library(&scratch);
    let first = ThemeDocument::open(library.theme_file("1780640224000_ONCE").unwrap())
        .unwrap()
        .theme()
        .clone();
    // The same video framed differently: another cache.
    let mut second = first.clone();
    second.background.placement.x += 1.0;
    second.label = "second".into();
    let mut player = previewing_player(&scratch, library, ffmpeg());
    player.tick().unwrap();
    player.preview(first);
    player.step().unwrap();
    player.preview(second);
    // A loaded CI runner builds a whole video slowly; the deadline only
    // guards against a build that never ends.
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    loop {
        player.step().unwrap();
        let status = player.preview_status().unwrap();
        assert_eq!(status.label, "second");
        match status.phase {
            PreviewPhase::Showing => break,
            PreviewPhase::Failed(why) => panic!("the preview failed: {why}"),
            _ => {}
        }
        assert!(std::time::Instant::now() < deadline, "it never showed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_video_still_can_be_any_frame_of_its_cache() {
    let scratch = Scratch::new();
    let mut video = VideoBackdrop::new(rgb_cache(&scratch.path("cache"), 10)).unwrap();
    assert_eq!(video.frames(), 3);
    let at = |video: &mut VideoBackdrop, n| video.picture_at(n).get_pixel(0, 0).0;
    assert!(near(at(&mut video, 2), [0, 0, 255]));
    assert!(near(at(&mut video, 1), [0, 255, 0]));
    assert!(near(at(&mut video, 0), [255, 0, 0]));
    assert!(near(at(&mut video, 99), [0, 0, 255]), "the last one");

    let mut picture = StaticBackdrop(RgbImage::from_pixel(1, 1, Rgb([9, 9, 9])));
    assert_eq!(picture.frames(), 1);
    assert_eq!(picture.picture_at(5).get_pixel(0, 0).0, [9, 9, 9]);
}

#[test]
fn media_size_reads_pictures_and_videos_and_refuses_what_is_neither() {
    let scratch = Scratch::new();
    for name in ["a.bmp", "a.webp", "a.png"] {
        let path = scratch.path(name);
        RgbImage::new(30, 20).save(&path).unwrap();
        assert_eq!(media_size(&path, None).unwrap(), (30, 20), "{name}");
    }
    let library = video_library(&scratch);
    let clip = library.media_path("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    assert_eq!(media_size(&clip, Some(&ffmpeg())).unwrap(), (320, 180));

    for name in ["junk.mp4", "junk.jpg"] {
        let path = scratch.path(name);
        fs::write(&path, b"not media").unwrap();
        assert!(media_size(&path, Some(&ffmpeg())).is_err(), "{name}");
    }
}
