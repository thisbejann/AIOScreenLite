//! Regression: the settings file round-trips, a hand-written file reads the
//! way it says, and a save applies to a running player without a restart.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_lcd::LcdKind;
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
    let backdrop = load_scene(&theme, &library(), lcd.info().canvas_size()).unwrap();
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

/// Three fans and the AIO LCD, as a user or the import writes them.
const FOUR_LCDS: &str = r#"
theme = "AIO-THEME"
brightness = 60

[[lcd]]
uid = "FA0000000001"
theme = "FAN-THEME"
rotation = 178
brightness = 40

[[lcd]]
uid = "FA0000000002"
rotation = -5

[[lcd]]
uid = "A10000000001"
rotation = 180
"#;

#[test]
fn an_old_settings_file_means_the_aio_lcd_and_no_fan() {
    let old = "theme = \"1796304118000_77aM\"\nbrightness = 60\nfps = 24\n";
    let settings = Settings::parse(old).unwrap();
    let aio = settings.for_lcd(LcdKind::Aio, "A10000000001").unwrap();
    assert_eq!(aio, settings, "the AIO LCD plays what the file always said");
    assert!(aio.rotation.is_none());
    assert_eq!(settings.for_lcd(LcdKind::Fan, "FA0000000001"), None);
    assert!(
        !settings.to_toml().contains("lcd]]"),
        "a save adds no table: {}",
        settings.to_toml()
    );
}

#[test]
fn each_lcd_has_its_own_theme_rotation_and_brightness() {
    let settings = Settings::parse(FOUR_LCDS).unwrap();
    let of = |kind, uid| {
        let s = settings.for_lcd(kind, uid).expect("it has a table");
        (s.theme.clone(), s.rotation.degrees(), s.brightness)
    };
    assert_eq!(
        of(LcdKind::Fan, "FA0000000001"),
        (Some("FAN-THEME".into()), 178, 40)
    );
    // What a fan's table leaves out is the default, never the AIO LCD's.
    assert_eq!(of(LcdKind::Fan, "FA0000000002"), (None, 355, 100));
    // What the AIO LCD's table leaves out is the file's top level.
    assert_eq!(
        of(LcdKind::Aio, "A10000000001"),
        (Some("AIO-THEME".into()), 180, 60)
    );
    assert_eq!(settings.for_lcd(LcdKind::Fan, "FA0000000003"), None);
    assert_eq!(Settings::parse(&settings.to_toml()).unwrap(), settings);
}

#[test]
fn an_lcd_table_that_cannot_be_right_is_reported() {
    for bad in [
        "[[lcd]]\nrotation = 5",
        "[[lcd]]\nuid = \"\"",
        "[[lcd]]\nuid = \"FA1\"\nbrightness = 101",
        "[[lcd]]\nuid = \"FA1\"\nrotation = 1.5",
        "[[lcd]]\nuid = \"FA1\"\nport = \"COM5\"",
        "[[lcd]]\nuid = \"FA1\"\n[[lcd]]\nuid = \"FA1\"",
    ] {
        assert!(Settings::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_followed_file_gives_one_lcds_settings() {
    let path = scratch("one-lcd");
    std::fs::write(&path, FOUR_LCDS).unwrap();
    let mut file = SettingsFile::new(&path).for_lcd(LcdKind::Fan, "FA0000000001");
    let Reload::Loaded(settings) = file.poll() else {
        panic!("the file is read")
    };
    assert_eq!(settings.brightness, 40);
    // Its table is gone: it keeps what it had until it is closed.
    std::fs::write(&path, "brightness = 10\n").unwrap();
    assert_eq!(file.poll(), Reload::Unchanged);
    std::fs::remove_file(&path).unwrap();
}
