//! Regression: the settings file round-trips, a hand-written file reads the
//! way it says, and a save applies to a running player without a restart.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_player::fake::{FakeClock, FakeSignals};
use aioscreen_player::{
    load_scene, Clock, LocalTime, NoSensors, PlaybackState, Player, Reload, RuleWhen, Settings,
    SettingsFile, TriggerAction,
};
use common::*;

const HAND_WRITTEN: &str = r#"
# How long a change must hold before the LCD follows it.
debounce_ms = 750

[triggers]
focused = "keep"
maximized = "stop"
fullscreen = "lcd-off"
audio = "pause"
# display_asleep is left out: it keeps its default.

[[app_rule]]
program = "obs64.exe"
when = "running"
action = "keep"

[[app_rule]]
program = 'C:/Games/game.exe'
when = "focused"
action = "stop"
"#;

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("aioscreen-settings-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("settings.toml")
}

#[test]
fn the_defaults_are_the_documented_ones_and_round_trip() {
    let settings = Settings::default();
    assert_eq!(settings.debounce_ms, 500);
    assert_eq!(settings.triggers.focused, TriggerAction::Keep);
    assert_eq!(settings.triggers.maximized, TriggerAction::Pause);
    assert_eq!(settings.triggers.fullscreen, TriggerAction::Stop);
    assert_eq!(settings.triggers.audio, TriggerAction::Keep);
    assert_eq!(settings.triggers.display_asleep, TriggerAction::LcdOff);
    assert!(settings.app_rules.is_empty());
    assert_eq!(Settings::parse(&settings.to_toml()).unwrap(), settings);
    assert_eq!(
        Settings::parse("").unwrap(),
        settings,
        "an empty file is the defaults"
    );
}

#[test]
fn a_hand_written_file_reads_as_written_and_round_trips() {
    let settings = Settings::parse(HAND_WRITTEN).unwrap();
    assert_eq!(settings.debounce_ms, 750);
    assert_eq!(settings.triggers.maximized, TriggerAction::Stop);
    assert_eq!(settings.triggers.fullscreen, TriggerAction::LcdOff);
    assert_eq!(settings.triggers.audio, TriggerAction::Pause);
    assert_eq!(settings.triggers.display_asleep, TriggerAction::LcdOff);
    assert_eq!(settings.app_rules.len(), 2);
    assert_eq!(settings.app_rules[0].when, RuleWhen::Running);
    assert_eq!(settings.app_rules[1].action, TriggerAction::Stop);
    assert_eq!(Settings::parse(&settings.to_toml()).unwrap(), settings);
}

#[test]
fn a_bad_file_is_an_error_not_a_crash() {
    for bad in [
        "debounce_ms = \"soon\"",
        "[triggers]\nmaximized = \"explode\"",
        "[[[nope",
    ] {
        assert!(Settings::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_saved_file_is_picked_up_and_a_broken_save_keeps_the_last_good_settings() {
    let path = scratch("reload");
    let mut file = SettingsFile::new(&path);
    assert!(
        matches!(file.poll(), Reload::Loaded(s) if s == Settings::default()),
        "no file yet: the defaults"
    );
    assert_eq!(file.poll(), Reload::Unchanged);

    std::fs::write(&path, "[triggers]\nmaximized = \"stop\"\n").unwrap();
    let Reload::Loaded(settings) = file.poll() else {
        panic!("a new file is read")
    };
    assert_eq!(settings.triggers.maximized, TriggerAction::Stop);
    assert_eq!(file.poll(), Reload::Unchanged);

    std::fs::write(&path, "[triggers]\nmaximized = \"explode please\"\n").unwrap();
    assert!(matches!(file.poll(), Reload::Invalid(_)));
    assert_eq!(file.poll(), Reload::Unchanged, "it complains once");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn saving_the_file_changes_a_running_player_without_a_restart() {
    let path = scratch("live");
    std::fs::write(&path, "[triggers]\nmaximized = \"keep\"\n").unwrap();
    let theme = theme("Space");
    let lcd = connected_lcd();
    let backdrop = load_scene(
        &theme,
        &library(),
        lcd.info().canvas_size(lcd.info().screen()),
    )
    .unwrap();
    let signals = FakeSignals::default();
    let mut player: Player<FakeTransport, NoSensors, FakeClock> = Player::new(
        lcd,
        renderer(&theme),
        Box::new(backdrop),
        NoSensors,
        FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 0, 0)),
    )
    .with_signals(signals.clone())
    .with_settings_file(SettingsFile::new(&path));
    signals.set(|pc| pc.maximized = true);

    let mut run_to = |seconds: u64| {
        let until = Duration::from_secs(seconds);
        player.run(|c| c.monotonic() < until).unwrap();
        player.playback_state()
    };
    assert_eq!(run_to(4), PlaybackState::Playing, "this file keeps running");
    std::fs::write(
        &path,
        "[triggers]\nmaximized = \"pause\"\n# saved while running\n",
    )
    .unwrap();
    assert_eq!(run_to(8), PlaybackState::Paused, "the save applied");
    std::fs::write(&path, "[triggers]\nmaximized = \"lcd-off\"\n").unwrap();
    assert_eq!(run_to(12), PlaybackState::LcdOff);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn the_tray_apps_settings_have_their_documented_defaults_and_limits() {
    let settings = Settings::default();
    assert_eq!(settings.theme, None);
    assert_eq!(
        (settings.fps, settings.brightness, settings.cache_limit_mb),
        (30, 100, 2048)
    );
    let text = "theme = \"1796304118000_77aM\"
fps = 60
brightness = 0
cache_limit_mb = 512
";
    let read = Settings::parse(text).unwrap();
    assert_eq!(read.theme.as_deref(), Some("1796304118000_77aM"));
    assert_eq!(
        (read.fps, read.brightness, read.cache_limit_mb),
        (60, 0, 512)
    );
    assert_eq!(Settings::parse(&read.to_toml()).unwrap(), read);
    for bad in ["fps = 0", "fps = 61", "brightness = 101", "brightness = -1"] {
        assert!(Settings::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_misspelled_key_is_reported_not_silently_ignored() {
    for bad in [
        "[triggers]\nfullscren = \"pause\"",
        "debounce = 5",
        "[[app_rule]]\nprogram = \"a.exe\"\nwhen = \"running\"\naction = \"stop\"\nextra = 1",
    ] {
        assert!(Settings::parse(bad).is_err(), "{bad}");
    }
}
