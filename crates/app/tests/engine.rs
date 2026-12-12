//! Integration: the tray app's engine, the player thread the tray and the
//! settings window talk to, on a made-up LCD with the fixture Themes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aioscreen_lcd::null;
use aioscreen_player::PlaybackState;
use aioscreen_theme::Library;
use aioscreenlite::engine::{Engine, Options, Status};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures")
}

fn scratch_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "aioscreenlite-engine-{name}-{}",
        std::process::id()
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = scratch_path(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn start(name: &str, settings: &str) -> Engine {
    start_tapped(name, settings, None)
}

fn start_tapped(name: &str, settings: &str, tap: Option<PathBuf>) -> Engine {
    let dir = scratch(name);
    std::fs::write(dir.join("settings.toml"), settings).unwrap();
    let options = Options {
        library: Library::new(fixtures().join("library")),
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap,
        diag_pipe: None,
        test_signals: false,
    };
    Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {})
}

fn wait_for(engine: &Engine, within: Duration, done: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + within;
    loop {
        let status = engine.status();
        if done(&status) || Instant::now() > deadline {
            return status;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Every Trigger kept, so nothing on the test machine pauses the player.
const KEEP_ALL: &str = r#"
theme = "1796304118000_77aM"
[triggers]
focused = "keep"
maximized = "keep"
fullscreen = "keep"
audio = "keep"
display_asleep = "keep"
"#;

#[test]
fn the_trays_pause_shows_as_soon_as_the_player_pauses() {
    let engine = start("pause-now", KEEP_ALL);
    let playing = wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    assert_eq!(playing.state, Some(PlaybackState::Playing), "{playing:?}");
    // Let the player settle into its idle wait (a second between ticks).
    std::thread::sleep(Duration::from_millis(300));
    assert!(engine.toggle_hold());
    // The player wakes on the command and ticks at once; its state is shown
    // right after that tick, not after the next wait.
    let paused = wait_for(&engine, Duration::from_millis(400), |s| {
        s.state == Some(PlaybackState::Paused)
    });
    assert_eq!(paused.state, Some(PlaybackState::Paused), "{paused:?}");
    assert_eq!(paused.reason, "tray -> pause");
    engine.quit();
}

#[test]
fn a_quick_second_click_resumes_instead_of_pausing_twice() {
    let engine = start("double-click", KEEP_ALL);
    wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    assert!(engine.toggle_hold(), "the first click pauses");
    assert!(engine.status().held, "the menu says Resume at once");
    assert!(!engine.toggle_hold(), "the second click resumes");
    assert!(!engine.status().held);
    std::thread::sleep(Duration::from_millis(1500));
    let status = engine.status();
    assert_eq!(status.state, Some(PlaybackState::Playing), "{status:?}");
    assert!(!status.reason.starts_with("tray"), "{status:?}");
    engine.quit();
}

/// A stand-in ffmpeg that takes seconds and makes nothing, as a long video's
/// first Frame Cache build does (then fails, which leaves the old Scene).
fn slow_ffmpeg(dir: &Path) -> PathBuf {
    let bat = dir.join("slow-ffmpeg.bat");
    std::fs::write(&bat, "@ping -n 5 127.0.0.1 >nul\r\n@exit /b 1\r\n").unwrap();
    bat
}

/// The fixture Themes, plus a made-up file for the video Theme's Background
/// (only hashed: the stand-in ffmpeg never reads it).
fn video_library(dir: &Path) -> Library {
    let root = dir.join("library");
    for sub in ["themes", "media/image"] {
        let from = fixtures().join("library").join(sub);
        std::fs::create_dir_all(root.join(sub)).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), root.join(sub).join(entry.file_name())).unwrap();
        }
    }
    let video = root.join("media/video/ht_309b4a4408808973966eacdd6ebb12ca.mp4");
    std::fs::create_dir_all(video.parent().unwrap()).unwrap();
    std::fs::write(video, b"not really a video").unwrap();
    Library::new(root)
}

#[test]
fn the_player_answers_while_a_frame_cache_builds() {
    let dir = scratch("building");
    let settings = dir.join("settings.toml");
    std::fs::write(&settings, KEEP_ALL).unwrap();
    let options = Options {
        library: video_library(&dir),
        settings_path: settings.clone(),
        cache_root: dir.join("cache"),
        ffmpeg: Some(slow_ffmpeg(&dir)),
        tap: None,
        diag_pipe: None,
        test_signals: false,
    };
    let engine = Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {});
    wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    // Pick the video Theme: its Frame Cache takes the stand-in seconds.
    let video = KEEP_ALL.replace("1796304118000_77aM", "1780640224000_ONCE");
    std::fs::write(&settings, video).unwrap();
    engine.send(aioscreenlite::engine::Command::SettingsSaved);
    let building = wait_for(&engine, Duration::from_secs(3), |s| {
        s.note
            .as_deref()
            .is_some_and(|n| n.starts_with("Preparing"))
    });
    assert!(building.note.is_some(), "{building:?}");
    // Mid-build, the tray's Pause still reaches the LCD at once.
    std::thread::sleep(Duration::from_millis(300));
    engine.toggle_hold();
    let paused = wait_for(&engine, Duration::from_millis(800), |s| {
        s.state == Some(PlaybackState::Paused)
    });
    assert_eq!(paused.state, Some(PlaybackState::Paused), "{paused:?}");
    // And Quit turns the LCD off without waiting for the build.
    let began = Instant::now();
    engine.quit();
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "quit took {:?}",
        began.elapsed()
    );
}

/// The newest frame Frame Tap wrote to `dir`, once there is one.
fn newest_frame(dir: &Path) -> Option<image::RgbImage> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
        .collect();
    names.sort();
    let bytes = std::fs::read(names.last()?).ok()?;
    Some(image::load_from_memory(&bytes).ok()?.to_rgb8())
}

/// The brightest value in the frame's first 59 rows: the panel's top edge,
/// where the 6.67" LCD's camera hole is.
fn brightest_at_the_top(frame: &image::RgbImage) -> u8 {
    (0..59)
        .flat_map(|y| (0..frame.width()).map(move |x| (x, y)))
        .flat_map(|(x, y)| frame.get_pixel(x, y).0)
        .max()
        .unwrap_or(0)
}

#[test]
fn turning_off_hide_camera_hole_redraws_the_theme_over_the_whole_panel() {
    let tap = scratch("camera-hole-tap");
    let engine = start_tapped("camera-hole", KEEP_ALL, Some(tap.clone()));
    wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    std::thread::sleep(Duration::from_millis(300));
    let hidden = newest_frame(&tap).expect("a frame was tapped");
    assert_eq!(hidden.dimensions(), (540, 1200));
    assert!(
        brightest_at_the_top(&hidden) < 12,
        "the Vendor App's black margin is drawn by default"
    );

    let settings = scratch_path("camera-hole").join("settings.toml");
    // Top-level keys go before KEEP_ALL's [triggers] table.
    std::fs::write(
        &settings,
        format!(
            "hide_camera_hole = false
{KEEP_ALL}"
        ),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let shown = loop {
        std::thread::sleep(Duration::from_millis(200));
        let frame = newest_frame(&tap).expect("frames go on");
        if brightest_at_the_top(&frame) >= 12 || Instant::now() > deadline {
            break frame;
        }
    };
    assert!(
        brightest_at_the_top(&shown) >= 12,
        "the picture reaches the panel's edge once the setting is off"
    );
    engine.quit();
}
