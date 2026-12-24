//! Edit Preview through the player core seam: a Theme document nobody saved
//! goes in, a fake LCD, fake clock and scripted PC state surround it, and
//! what reached the LCD comes out.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_player::fake::{FakeClock, FakeSignals};
use aioscreen_player::{
    load_scene, AppRule, Clock, LocalTime, NoSensors, PlaybackState, Player, PreviewHost,
    PreviewPhase, Rotation, RuleWhen, Settings, TriggerAction, PREVIEW_EVERY,
};
use aioscreen_theme::{NewItem, ThemeDocument};
use common::*;
use image::RgbImage;

type TestPlayer = Player<FakeTransport, NoSensors, FakeClock>;

fn clock() -> FakeClock {
    FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 58, 30))
}

fn host(cache: PathBuf) -> PreviewHost {
    PreviewHost {
        rotation: Rotation::NONE,
        library: library(),
        ffmpeg: None,
        cache_root: cache,
        // The fixture font only, so the picture is the same on every machine.
        font_dirs: Some(vec![manifest("tests/fixtures/fonts")]),
    }
}

/// A player of the empty "Space" Theme, able to preview, with the PC's
/// state scripted through the returned handle.
fn player(settings: Settings) -> (TestPlayer, FakeSignals) {
    let theme = theme("Space");
    let lcd = connected_lcd();
    let backdrop = load_scene(&theme, &library(), lcd.info().canvas_size()).unwrap();
    let signals = FakeSignals::default();
    let player = Player::new(
        lcd,
        renderer(&theme),
        Box::new(backdrop),
        NoSensors,
        clock(),
    )
    .with_settings(settings)
    .with_signals(signals.clone())
    .with_preview_host(host(std::env::temp_dir().join("aioscreen-preview-unused")));
    (player, signals)
}

/// The "Space" Theme with an empty `children` list (the Vendor App's own
/// file has none), as JSON.
fn space_json() -> String {
    std::fs::read_to_string(manifest(
        "tests/fixtures/library/themes/41_2400_1080_Space.json",
    ))
    .unwrap()
    .replacen('{', "{\"children\": [],", 1)
}

/// The "Space" document with a text Item added at `by` pixels from the left.
fn document(by: f64) -> aioscreen_theme::Theme {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "aioscreen-preview-doc-{}-{n}.json",
        std::process::id()
    ));
    std::fs::write(&path, space_json()).unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    doc.add(NewItem::Text("PREVIEW".into()), 200.0 + by, 300.0)
        .unwrap();
    doc.theme().clone()
}

/// The settings' Theme, "Space", on its own.
fn blank() -> RgbImage {
    played_directly(&theme("Space"))
}

/// The frame a player makes of `theme` played directly, for comparison.
fn played_directly(theme: &aioscreen_theme::Theme) -> RgbImage {
    let lcd = connected_lcd();
    let backdrop = load_scene(theme, &library(), lcd.info().canvas_size()).unwrap();
    let mut player = Player::new(lcd, renderer(theme), Box::new(backdrop), NoSensors, clock());
    player.tick().unwrap();
    last_frame(player)
}

fn last_frame(player: TestPlayer) -> RgbImage {
    frames_of(player).pop().expect("a frame was sent")
}

fn frames_of(player: TestPlayer) -> Vec<RgbImage> {
    let (lcd, _) = player.into_parts();
    sent(&lcd.into_transport())
        .into_iter()
        .filter_map(|s| match s {
            Sent::Frame(jpeg) => Some(
                image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
                    .unwrap()
                    .to_rgb8(),
            ),
            _ => None,
        })
        .collect()
}

/// Mean difference per colour channel, 0 to 255.
fn difference(a: &RgbImage, b: &RgbImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let total: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    total as f64 / a.as_raw().len() as f64
}

/// `actual` is `expected` and not `other`: it is much nearer to the one
/// (the JPEG noise between two renderings of a picture is small next to a
/// Theme's own difference).
fn shows(actual: &RgbImage, expected: &RgbImage, other: &RgbImage) -> bool {
    difference(actual, expected) * 4.0 < difference(actual, other)
}

/// Settings where the usual Triggers would pause or stop the player.
fn pausing() -> Settings {
    let mut settings = Settings::default();
    settings.triggers.maximized = TriggerAction::Pause;
    settings.triggers.fullscreen = TriggerAction::Stop;
    settings.triggers.display_asleep = TriggerAction::LcdOff;
    settings
}

#[test]
fn a_preview_document_reaches_the_lcd() {
    let (mut player, _) = player(Settings::default());
    player.tick().unwrap();
    let edited = document(0.0);
    player.preview(edited.clone());
    player.tick().unwrap();
    assert!(player.is_previewing());
    let frames = frames_of(player);
    assert!(
        shows(&frames[1], &played_directly(&edited), &blank()),
        "the LCD changed to the previewed Theme"
    );
}

#[test]
fn a_burst_of_updates_shows_the_newest_one_once() {
    let (mut player, _) = player(Settings::default());
    player.tick().unwrap();
    for by in 0..20 {
        player.preview(document(f64::from(by) * 10.0));
    }
    player.tick().unwrap();
    let newest = document(190.0);
    let frames = frames_of(player);
    assert_eq!(frames.len(), 2, "one frame for the whole burst");
    assert!(shows(&frames[1], &played_directly(&newest), &blank()));
    assert!(
        difference(&frames[1], &played_directly(&newest))
            < difference(&frames[1], &played_directly(&document(0.0))),
        "it is the newest of the burst"
    );
}

#[test]
fn updates_are_applied_a_few_times_a_second_at_most() {
    let (mut player, _) = player(Settings::default());
    player.tick().unwrap();
    // A drag: ten updates in the same instant, again after each wait.
    let rounds = 8;
    for round in 0..rounds {
        for step in 0..10 {
            player.preview(document(f64::from(round * 10 + step)));
            player.tick().unwrap();
        }
        player.step().unwrap();
    }
    let (lcd, clock) = player.into_parts();
    let elapsed = clock.monotonic().as_secs_f64();
    let sent = sent(&lcd.into_transport());
    let changes = distinct_frames(&sent) as f64;
    let allowed = elapsed / PREVIEW_EVERY.as_secs_f64() + 2.0;
    assert!(elapsed >= 1.5, "the drag took {elapsed:.2} s");
    assert!(
        changes <= allowed,
        "{changes} pictures in {elapsed:.2} s is over the limit ({allowed})"
    );
    assert!(changes >= 5.0, "the preview kept up: {changes} pictures");
}

#[test]
fn maximized_fullscreen_and_app_rules_are_ignored_while_previewing() {
    let mut settings = pausing();
    settings.app_rules.push(AppRule {
        program: "game.exe".into(),
        when: RuleWhen::Running,
        action: TriggerAction::LcdOff,
    });
    let (mut player, signals) = player(settings);
    player.tick().unwrap();
    player.preview(document(0.0));
    signals.set(|pc| {
        pc.maximized = true;
        pc.fullscreen = true;
        pc.running = vec!["game.exe".into()];
    });
    for _ in 0..4 {
        player.step().unwrap();
        assert_eq!(player.playback_state(), PlaybackState::Playing);
    }
    assert_eq!(player.reason(), "Edit Preview");
    // Ending hands the policy its answer at once: the App Rule wins.
    player.end_preview();
    player.tick().unwrap();
    assert_eq!(player.playback_state(), PlaybackState::LcdOff);
    assert!(
        player.reason().starts_with("App Rule"),
        "{}",
        player.reason()
    );
}

#[test]
fn a_display_asleep_still_turns_the_lcd_off_during_a_preview() {
    let (mut player, signals) = player(pausing());
    player.tick().unwrap();
    player.preview(document(0.0));
    player.tick().unwrap();
    signals.set(|pc| pc.display_asleep = true);
    // The debounce (half a second) still applies.
    for _ in 0..3 {
        player.step().unwrap();
    }
    assert_eq!(player.playback_state(), PlaybackState::LcdOff);
    assert_eq!(player.reason(), "display asleep -> LCD off (Edit Preview)");
    assert!(player.is_previewing(), "the preview waits for the display");
    signals.set(|pc| pc.display_asleep = false);
    for _ in 0..3 {
        player.step().unwrap();
    }
    assert_eq!(player.playback_state(), PlaybackState::Playing);
    let frames = frames_of(player);
    assert!(
        shows(
            frames.last().unwrap(),
            &played_directly(&document(0.0)),
            &blank()
        ),
        "the preview is back when the display wakes"
    );
}

#[test]
fn ending_restores_the_settings_theme_and_the_policys_current_answer() {
    let (mut player, signals) = player(pausing());
    player.tick().unwrap();
    player.preview(document(0.0));
    player.tick().unwrap();
    signals.set(|pc| pc.maximized = true);
    for _ in 0..4 {
        player.step().unwrap();
    }
    assert_eq!(player.playback_state(), PlaybackState::Playing);
    player.end_preview();
    assert!(!player.is_previewing());
    player.tick().unwrap();
    assert_eq!(
        player.playback_state(),
        PlaybackState::Paused,
        "the maximized window counts again"
    );
    assert_eq!(player.preview_status(), None);
    let frames = frames_of(player);
    assert!(
        shows(
            frames.last().unwrap(),
            &blank(),
            &played_directly(&document(0.0))
        ),
        "the settings' Theme is back on the LCD"
    );
}

#[test]
fn a_theme_switched_during_a_preview_is_what_comes_back() {
    let (mut player, _) = player(Settings::default());
    player.tick().unwrap();
    player.preview(document(0.0));
    player.tick().unwrap();
    // The settings now name another Theme: it waits behind the preview.
    let other = theme("WatchingUniverse");
    let backdrop = load_scene(&other, &library(), connected_lcd().info().canvas_size()).unwrap();
    player.set_scene(renderer(&other), Box::new(backdrop), None);
    player.tick().unwrap();
    player.end_preview();
    player.tick().unwrap();
    let frames = frames_of(player);
    assert!(shows(
        frames.last().unwrap(),
        &played_directly(&other),
        &blank()
    ));
}

#[test]
fn a_player_that_cannot_preview_says_so_and_keeps_playing() {
    let theme = theme("Space");
    let lcd = connected_lcd();
    let backdrop = load_scene(&theme, &library(), lcd.info().canvas_size()).unwrap();
    let mut player: TestPlayer = Player::new(
        lcd,
        renderer(&theme),
        Box::new(backdrop),
        NoSensors,
        clock(),
    );
    player.tick().unwrap();
    player.preview(document(0.0));
    player.tick().unwrap();
    let status = player.preview_status().expect("previewing");
    assert!(
        matches!(status.phase, PreviewPhase::Failed(_)),
        "{status:?}"
    );
    let frames = frames_of(player);
    assert!(
        frames.iter().all(|f| difference(f, &frames[0]) == 0.0),
        "the LCD shows what it did"
    );
}

#[cfg(windows)]
#[test]
fn diag_shows_when_a_preview_is_active() {
    use aioscreen_player::{diag, DiagHub};

    let pipe = format!("aioscreen-test-preview-{}", std::process::id());
    let (player, _) = player(Settings::default());
    let hub = DiagHub::new("Space", connected_lcd().info());
    diag::serve(std::sync::Arc::clone(&hub), &pipe).unwrap();
    let mut player = player.with_diag(hub);
    player.tick().unwrap();
    let report = diag::read(&pipe).unwrap();
    assert!(report.contains("preview=off"), "{report}");
    player.preview(document(0.0));
    player.tick().unwrap();
    let report = diag::read(&pipe).unwrap();
    assert!(report.contains("preview=showing \"Space\""), "{report}");
    player.end_preview();
    player.tick().unwrap();
    let report = diag::read(&pipe).unwrap();
    assert!(report.contains("preview=off"), "{report}");
}

#[test]
fn the_developers_preview_file_drives_a_preview_and_ending_it() {
    let dir = std::env::temp_dir().join(format!("aioscreen-preview-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("preview.json");
    let (player, _) = player(Settings::default());
    let mut player = player.with_preview_file(&file);
    player.tick().unwrap();
    assert!(!player.is_previewing(), "no file, no preview");
    std::fs::write(&file, space_json()).unwrap();
    player.step().unwrap();
    player.step().unwrap();
    assert!(player.is_previewing());
    std::fs::remove_file(&file).unwrap();
    player.step().unwrap();
    player.step().unwrap();
    assert!(!player.is_previewing(), "removing the file ends it");
    let _ = std::fs::remove_dir_all(&dir);
}

#[allow(dead_code)]
fn unused(_: Duration) {}
