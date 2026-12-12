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

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aioscreenlite-engine-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn start(name: &str, settings: &str) -> Engine {
    let dir = scratch(name);
    std::fs::write(dir.join("settings.toml"), settings).unwrap();
    let options = Options {
        library: Library::new(fixtures().join("library")),
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap: None,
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
