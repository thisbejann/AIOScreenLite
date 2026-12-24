//! Integration: the tray app's engine, the player thread the tray and the
//! settings window talk to, on a made-up LCD with the fixture Themes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aioscreen_lcd::null;
use aioscreen_player::PlaybackState;
use aioscreen_theme::Library;
use aioscreenlite::engine::{Engine, Options, Status};

mod common;
use common::Scratch;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures")
}

fn scratch(name: &str) -> Scratch {
    Scratch::new(&format!("aioscreenlite-engine-{name}"))
}

/// The engine and its folder; the engine drops first, then the folder goes.
fn start(name: &str, settings: &str) -> (Scratch, Engine) {
    start_tapped(name, settings, None)
}

fn start_tapped(name: &str, settings: &str, tap: Option<PathBuf>) -> (Scratch, Engine) {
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
        preview_file: None,
        copying: false,
    };
    let engine = Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {});
    (dir, engine)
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
    let (_dir, engine) = start("pause-now", KEEP_ALL);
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
    let (_dir, engine) = start("double-click", KEEP_ALL);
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
        preview_file: None,
        copying: false,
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
    let (dir, engine) = start_tapped("camera-hole", KEEP_ALL, Some(tap.to_path_buf()));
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

    let settings = dir.join("settings.toml");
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

/// The engine over a copy of the fixture Themes, Frame Tap on, playing the
/// still picture Theme "Space": nothing on it changes unless its file does.
fn start_on_a_copy(name: &str) -> (Scratch, Scratch, Engine, PathBuf) {
    let tap = scratch(&format!("{name}-tap"));
    let dir = scratch(name);
    std::fs::write(dir.join("settings.toml"), KEEP_ALL).unwrap();
    let library = video_library(&dir);
    let themes = library.root().join("themes");
    let options = Options {
        library,
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap: Some(tap.to_path_buf()),
        diag_pipe: None,
        test_signals: false,
        preview_file: None,
        copying: false,
    };
    let engine = Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {});
    let playing = wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    assert_eq!(playing.theme_id, "1796304118000_77aM", "{playing:?}");
    // Let the first frames land and the watcher settle.
    std::thread::sleep(Duration::from_millis(500));
    (tap, dir, engine, themes)
}

/// Replaces `path` the way a save does: a temporary file beside it, renamed
/// over it.
fn save(path: &Path, text: &str) {
    let temp = path.with_file_name(format!(
        ".{}.{}-0.tmp",
        path.file_name().unwrap().to_string_lossy(),
        std::process::id()
    ));
    std::fs::write(&temp, text).unwrap();
    std::fs::rename(&temp, path).unwrap();
}

/// The newest tapped frame once it differs from `before`, and how long that
/// took; `None` when it never did within `within`.
fn changed_frame(
    tap: &Path,
    before: &image::RgbImage,
    within: Duration,
) -> Option<(image::RgbImage, Duration)> {
    let began = Instant::now();
    while began.elapsed() < within {
        if let Some(frame) = newest_frame(tap).filter(|f| f != before) {
            return Some((frame, began.elapsed()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn a_theme_saved_on_disk_reaches_the_lcd_within_a_second() {
    let (tap, _dir, engine, themes) = start_on_a_copy("reload");
    let before = newest_frame(&tap).expect("a frame was tapped");
    let file = themes.join("41_2400_1080_Space.json");
    let text = std::fs::read_to_string(&file).unwrap();
    // The picture moves right, as `aioscreen theme move` moves an Item.
    save(&file, &text.replace("\"x\": 2.75,", "\"x\": 30,"));
    let (_, took) = changed_frame(&tap, &before, Duration::from_secs(5))
        .expect("the saved Theme reached the LCD");
    // A debug build on a CI runner decodes the 2400x1080 Background slowly
    // (about 1.5 s there); the release player takes about 0.3 s. The bound
    // catches a reload that waits for some later event.
    assert!(took < Duration::from_millis(2500), "took {took:?}");
    let status = engine.status();
    assert_eq!(status.theme_id, "1796304118000_77aM");
    assert_eq!(status.note, None);
    engine.quit();
}

#[test]
fn a_save_that_does_not_parse_keeps_the_last_good_theme_playing() {
    let (tap, _dir, engine, themes) = start_on_a_copy("broken");
    let before = newest_frame(&tap).expect("a frame was tapped");
    let file = themes.join("41_2400_1080_Space.json");
    let good = std::fs::read_to_string(&file).unwrap();
    // Half a file, as a writer that does not replace atomically leaves it.
    std::fs::write(&file, &good[..good.len() / 2]).unwrap();
    assert!(
        changed_frame(&tap, &before, Duration::from_millis(1500)).is_none(),
        "a broken save changed the LCD"
    );
    let status = engine.status();
    assert_eq!(status.state, Some(PlaybackState::Playing), "{status:?}");
    assert_eq!(status.theme_id, "1796304118000_77aM");
    assert_eq!(status.note, None);
    // The next good save plays.
    save(&file, &good.replace("\"x\": 2.75,", "\"x\": 30,"));
    assert!(
        changed_frame(&tap, &before, Duration::from_secs(5)).is_some(),
        "the good save after a broken one reached the LCD"
    );
    engine.quit();
}

#[test]
fn adding_and_deleting_a_theme_file_updates_the_theme_list() {
    let (_tap, _dir, engine, themes) = start_on_a_copy("list");
    let count = engine.status().themes.len();
    let space = std::fs::read_to_string(themes.join("41_2400_1080_Space.json")).unwrap();
    let added = themes.join("99_2400_1080_Another.json");
    save(
        &added,
        &space
            .replace("1796304118000_77aM", "1796304118001_ADDD")
            .replace("\"label\": \"", "\"label\": \"Another "),
    );
    let grown = wait_for(&engine, Duration::from_secs(5), |s| {
        s.themes.iter().any(|t| t.id == "1796304118001_ADDD")
    });
    assert_eq!(grown.themes.len(), count + 1, "{:?}", grown.themes);
    std::fs::remove_file(&added).unwrap();
    let shrunk = wait_for(&engine, Duration::from_secs(5), |s| s.themes.len() == count);
    assert_eq!(shrunk.themes.len(), count, "{:?}", shrunk.themes);
    engine.quit();
}

#[test]
fn with_no_theme_to_play_a_theme_saved_later_plays() {
    let dir = scratch("none-yet");
    std::fs::write(dir.join("settings.toml"), KEEP_ALL).unwrap();
    let library = video_library(&dir);
    let themes = library.root().join("themes");
    let space = std::fs::read_to_string(themes.join("41_2400_1080_Space.json")).unwrap();
    for entry in std::fs::read_dir(&themes).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let options = Options {
        library,
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap: None,
        diag_pipe: None,
        test_signals: false,
        preview_file: None,
        copying: false,
    };
    let engine = Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {});
    let waiting = wait_for(&engine, Duration::from_secs(10), |s| {
        s.note
            .as_deref()
            .is_some_and(|n| n.starts_with("No Theme fits"))
    });
    assert!(waiting.note.is_some(), "{waiting:?}");
    save(&themes.join("41_2400_1080_Space.json"), &space);
    let playing = wait_for(&engine, Duration::from_secs(5), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    assert_eq!(playing.state, Some(PlaybackState::Playing), "{playing:?}");
    assert_eq!(playing.theme_id, "1796304118000_77aM");
    assert_eq!(playing.note, None);
    engine.quit();
}

/// The fixture "Space" Theme with an empty `children` list and a text Item
/// added: a document nobody has saved.
fn edited_space(dir: &Path) -> aioscreen_theme::Theme {
    use aioscreen_theme::{NewItem, ThemeDocument};
    let text = std::fs::read_to_string(fixtures().join("library/themes/41_2400_1080_Space.json"))
        .unwrap()
        .replacen('{', "{\"children\": [],", 1);
    let path = dir.join("space-edited.json");
    std::fs::write(&path, text).unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    doc.add(NewItem::Text("PREVIEW".into()), 300.0, 400.0)
        .unwrap();
    doc.theme().clone()
}

/// Issue #30: the tray's command channel gains "preview this Theme document"
/// and "end preview". The LCD plays the document, Diag-facing status says so,
/// and ending hands the LCD back to the settings' Theme.
#[test]
fn an_edit_preview_plays_a_document_and_ending_it_restores_the_theme() {
    let tap = scratch("preview-tap");
    let (dir, engine) = start_tapped("preview", KEEP_ALL, Some(tap.to_path_buf()));
    wait_for(&engine, Duration::from_secs(10), |s| {
        s.state == Some(PlaybackState::Playing)
    });
    std::thread::sleep(Duration::from_millis(300));
    let before = newest_frame(&tap).expect("a frame was tapped");
    assert_eq!(engine.status().preview, None);

    engine.preview(edited_space(&dir));
    let status = wait_for(&engine, Duration::from_secs(5), |s| {
        s.preview
            .as_ref()
            .is_some_and(|p| p.phase == aioscreen_player::PreviewPhase::Showing)
    });
    assert!(status.preview.is_some(), "{status:?}");
    // The real monitors may be asleep: "display asleep -> keep running (Edit Preview)".
    assert!(status.reason.ends_with("Edit Preview"), "{}", status.reason);
    std::thread::sleep(Duration::from_millis(300));
    let previewed = newest_frame(&tap).expect("a frame was tapped");
    assert_ne!(
        previewed.as_raw(),
        before.as_raw(),
        "the added text reached the LCD"
    );

    engine.end_preview();
    let status = wait_for(&engine, Duration::from_secs(5), |s| s.preview.is_none());
    assert_eq!(status.preview, None, "{status:?}");
    std::thread::sleep(Duration::from_millis(300));
    let after = newest_frame(&tap).expect("a frame was tapped");
    assert_eq!(
        after.as_raw(),
        before.as_raw(),
        "the settings' Theme is back"
    );
    engine.quit();
}

#[test]
fn renaming_the_playing_theme_keeps_it_playing_under_its_new_name() {
    let (_tap, _dir, engine, themes) = start_on_a_copy("rename");
    let file = themes.join("41_2400_1080_Space.json");
    // Mark it ours, so that saving a new name renames the file.
    let text = std::fs::read_to_string(&file).unwrap();
    save(&file, &text.replacen('{', "{\"aioscreenlite\": {},", 1));
    let mut doc = aioscreen_theme::ThemeDocument::open(&file).unwrap();
    doc.rename("Outer Space").unwrap();
    assert_ne!(doc.save().unwrap().path, file);

    let renamed = wait_for(&engine, Duration::from_secs(5), |s| {
        s.theme_label == "Outer Space"
    });
    assert_eq!(renamed.theme_label, "Outer Space", "{renamed:?}");
    assert_eq!(renamed.theme_id, "1796304118000_77aM");
    assert!(renamed
        .themes
        .iter()
        .any(|t| t.id == renamed.theme_id && t.label == "Outer Space"));
    std::thread::sleep(Duration::from_millis(500));
    let status = engine.status();
    assert_eq!(status.state, Some(PlaybackState::Playing), "{status:?}");
    assert_eq!(status.theme_id, "1796304118000_77aM");
    engine.quit();
}

#[test]
fn deleting_the_playing_theme_plays_the_first_theme_that_fits() {
    let (tap, dir, engine, themes) = start_on_a_copy("delete");
    let before = newest_frame(&tap).expect("a frame was tapped");
    std::fs::remove_file(themes.join("41_2400_1080_Space.json")).unwrap();

    // The first two that fit are videos, which do not load without ffmpeg:
    // the fallback goes past them.
    let universe = "1796860656000_SIGI";
    let fallen = wait_for(&engine, Duration::from_secs(20), |s| s.theme_id == universe);
    assert_eq!(fallen.theme_id, universe, "{fallen:?}");
    assert_eq!(fallen.note, None);
    assert!(
        changed_frame(&tap, &before, Duration::from_secs(5)).is_some(),
        "the fallback reached the LCD"
    );
    let settings = std::fs::read_to_string(dir.join("settings.toml")).unwrap();
    assert_eq!(settings, KEEP_ALL, "the settings are left alone");
    engine.quit();
}

#[test]
fn deleting_the_playing_theme_falls_back_past_a_broken_choice() {
    let (_tap, dir, engine, themes) = start_on_a_copy("delete-broken-choice");
    // The settings name a video that does not load without ffmpeg, so the
    // LCD stays on "Space".
    let broken = KEEP_ALL.replace("1796304118000_77aM", "1780640224000_ONCE");
    std::fs::write(dir.join("settings.toml"), broken).unwrap();
    let failed = wait_for(&engine, Duration::from_secs(20), |s| {
        s.note
            .as_deref()
            .is_some_and(|n| n.contains("would not load"))
    });
    assert_eq!(failed.theme_id, "1796304118000_77aM", "{failed:?}");
    std::fs::remove_file(themes.join("41_2400_1080_Space.json")).unwrap();

    let universe = "1796860656000_SIGI";
    let fallen = wait_for(&engine, Duration::from_secs(20), |s| s.theme_id == universe);
    assert_eq!(fallen.theme_id, universe, "{fallen:?}");
    engine.quit();
}

/// Issue #61: while the first copy runs, the LCD waits for its own Theme, and
/// plays it as soon as it is there.
#[test]
fn the_lcd_waits_for_its_theme_while_themes_are_copied() {
    let dir = scratch("copying");
    let library = video_library(&dir);
    let wanted = library.theme_file("1796304118000_77aM").unwrap();
    let text = std::fs::read(&wanted).unwrap();
    std::fs::remove_file(&wanted).unwrap();
    std::fs::write(dir.join("settings.toml"), KEEP_ALL).unwrap();
    let start = || {
        let options = Options {
            library: library.clone(),
            settings_path: dir.join("settings.toml"),
            cache_root: dir.join("cache"),
            ffmpeg: None,
            tap: None,
            diag_pipe: None,
            test_signals: false,
            preview_file: None,
            copying: true,
        };
        Engine::start(|| null::connect().map(|(lcd, _)| lcd), options, || {})
    };
    let engine = start();
    let waiting = wait_for(&engine, Duration::from_secs(10), |s| !s.themes.is_empty());
    assert!(waiting.copying && !waiting.themes.is_empty());
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(engine.status().state, None, "no other Theme meanwhile");
    // Quit is answered at once.
    let began = Instant::now();
    engine.quit();
    assert!(began.elapsed() < Duration::from_secs(2));

    let engine = start();
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(&wanted, text).unwrap();
    let playing = wait_for(&engine, Duration::from_secs(5), |s| s.state.is_some());
    assert_eq!(playing.theme_id, "1796304118000_77aM", "{playing:?}");
    assert!(playing.copying, "the copy goes on");
    engine.quit();

    // The copy ends without it: another plays.
    std::fs::remove_file(&wanted).unwrap();
    let engine = start();
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(engine.status().state, None);
    engine.set_copying(false);
    let playing = wait_for(&engine, Duration::from_secs(20), |s| s.state.is_some());
    assert!(
        !playing.theme_id.is_empty() && !playing.copying,
        "{playing:?}"
    );
    engine.quit();
}
