//! Integration: what the settings window edits (its model, the settings
//! file) reaches a running player core, end to end through the seam the tray
//! app uses: a fake LCD, scripted PC signals, a fake clock, and the real
//! settings file in between. No pixels are compared.

use std::path::{Path, PathBuf};
use std::time::Duration;

use aioscreen_lcd::fake::{Event, FakeTransport};
use aioscreen_lcd::protocol::{encode_command, Command};
use aioscreen_lcd::{Lcd, LcdKind};
use aioscreen_player::fake::{FakeClock, FakeSignals};
use aioscreen_player::{
    load_scene, Clock, FontBook, LocalTime, NoSensors, PlaybackState, Player, Renderer, RuleWhen,
    Settings, SettingsFile, TriggerAction,
};
use aioscreen_theme::{find, Library};
use aioscreenlite::model::{SettingsModel, Target, Trigger};

mod common;
use common::Scratch;

type TestPlayer = Player<FakeTransport, NoSensors, FakeClock>;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures")
}

/// A fresh folder and the settings file path inside it; keep the folder
/// alive for the whole test, it is deleted when dropped.
fn scratch(name: &str) -> (Scratch, PathBuf) {
    let dir = Scratch::new(&format!("aioscreenlite-model-{name}"));
    let path = dir.join("settings.toml");
    (dir, path)
}

/// A player of the fixture Theme "Space" on a fake 6.67" LCD, following the
/// settings file at `path` and the scripted `signals`.
fn player(path: &Path, signals: &FakeSignals) -> TestPlayer {
    let json = r#"{"data":{"uid":"TEST","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0"}}"#;
    let reply = encode_command(Command::GetDeviceInfo, json.as_bytes());
    let lcd = Lcd::connect(FakeTransport::replying([reply])).unwrap();
    let library = Library::new(fixtures().join("library"));
    let themes = library.themes().unwrap();
    let theme = find(&themes, "Space").unwrap();
    let backdrop = load_scene(theme, &library, lcd.info().canvas_size()).unwrap();
    let renderer = Renderer::new(
        theme,
        1200,
        &mut FontBook::new(vec![fixtures().join("fonts")]),
    );
    Player::new(
        lcd,
        renderer,
        Box::new(backdrop),
        NoSensors,
        FakeClock::starting_at(LocalTime::new(2026, 12, 12, 22, 0, 0)),
    )
    .with_signals(signals.clone())
    .with_settings_file(SettingsFile::new(path))
}

/// Runs the player until its fake clock has moved `seconds` further.
fn run_for(player: &mut TestPlayer, seconds: u64) -> PlaybackState {
    let mut until = None;
    player
        .run(|c| {
            let until = *until.get_or_insert(c.monotonic() + Duration::from_secs(seconds));
            c.monotonic() < until
        })
        .unwrap();
    player.playback_state()
}

#[test]
fn a_trigger_action_picked_in_the_window_moves_the_running_player() {
    let (_dir, path) = scratch("trigger");
    let signals = FakeSignals::default();
    signals.set(|pc| pc.maximized = true);
    let mut model = SettingsModel::load(&path);
    model
        .set_trigger(Trigger::Maximized, TriggerAction::Keep)
        .unwrap();
    let mut player = player(&path, &signals);
    assert_eq!(run_for(&mut player, 3), PlaybackState::Playing);

    model
        .set_trigger(Trigger::Maximized, TriggerAction::Stop)
        .unwrap();
    assert_eq!(
        run_for(&mut player, 3),
        PlaybackState::Stopped,
        "the save applied live"
    );
    assert!(
        player.reason().starts_with("maximized app"),
        "{}",
        player.reason()
    );

    model
        .set_trigger(Trigger::Maximized, TriggerAction::LcdOff)
        .unwrap();
    assert_eq!(run_for(&mut player, 3), PlaybackState::LcdOff);
}

#[test]
fn an_app_rule_added_in_the_window_beats_the_triggers() {
    let (_dir, path) = scratch("rule");
    let signals = FakeSignals::default();
    signals.set(|pc| {
        pc.fullscreen = true;
        pc.running = vec!["obs64.exe".into()];
    });
    let mut model = SettingsModel::load(&path);
    let mut player = player(&path, &signals);
    assert_eq!(
        run_for(&mut player, 3),
        PlaybackState::Stopped,
        "fullscreen -> stop by default"
    );

    // Browsing to the exe gives a full path: the rule keeps the name.
    model
        .add_rule(
            r"C:\Program Files\obs-studio\bin\64bit\obs64.exe",
            RuleWhen::Running,
            TriggerAction::Keep,
        )
        .unwrap();
    assert_eq!(model.settings().app_rules[0].program, "obs64.exe");
    assert_eq!(
        run_for(&mut player, 3),
        PlaybackState::Playing,
        "the App Rule wins"
    );
    assert!(player.reason().contains("App Rule"), "{}", player.reason());
    assert!(
        signals.needs().programs.contains(&"obs64.exe".to_owned()),
        "the player now watches the rule's program"
    );

    // Picking the same program again changes the rule instead of doubling it.
    model
        .add_rule("OBS64.EXE", RuleWhen::Running, TriggerAction::Pause)
        .unwrap();
    assert_eq!(model.settings().app_rules.len(), 1);
    assert_eq!(run_for(&mut player, 3), PlaybackState::Paused);

    model.remove_rule(0).unwrap();
    assert_eq!(
        run_for(&mut player, 3),
        PlaybackState::Stopped,
        "back to the Trigger"
    );
}

#[test]
fn brightness_from_the_window_reaches_the_lcd_live() {
    let (_dir, path) = scratch("brightness");
    let signals = FakeSignals::default();
    let mut model = SettingsModel::load(&path);
    let mut player = player(&path, &signals);
    run_for(&mut player, 2);
    model.set_brightness(&Target::Aio, 40).unwrap();
    run_for(&mut player, 2);
    let (lcd, _) = player.into_parts();
    let wanted = encode_command(Command::SetBacklight, &[40]);
    let sent = lcd
        .into_transport()
        .events
        .into_iter()
        .any(|e| matches!(e, Event::Write(bytes) if bytes == wanted));
    assert!(sent, "the LCD was told the new level");
}

#[test]
fn the_window_saves_a_file_that_reads_back_as_the_same_settings() {
    let (_dir, path) = scratch("roundtrip");
    let mut model = SettingsModel::load(&path);
    model.set_theme(&Target::Aio, "1796304118000_77aM").unwrap();
    model.set_fps(45).unwrap();
    model.set_cache_limit_mb(4096).unwrap();
    model.set_debounce_ms(750).unwrap();
    model.set_hide_camera_hole(false).unwrap();
    model
        .add_rule("game.exe", RuleWhen::Focused, TriggerAction::LcdOff)
        .unwrap();
    model
        .set_rule(0, RuleWhen::Running, TriggerAction::Stop)
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let read = Settings::parse(&text).unwrap();
    assert_eq!(&read, model.settings());
    assert_eq!(read.theme.as_deref(), Some("1796304118000_77aM"));
    assert!(!read.hide_camera_hole);
    assert_eq!(
        (read.fps, read.cache_limit_mb, read.debounce_ms),
        (45, 4096, 750)
    );
    assert_eq!(SettingsModel::load(&path).settings(), model.settings());
    // Out-of-range values are held to what the player accepts.
    model.set_fps(500).unwrap();
    assert_eq!(model.settings().fps, 60);
}

#[test]
fn a_hand_edit_with_a_mistake_is_reported_and_never_overwritten() {
    let (_dir, path) = scratch("broken");
    let typo = "[triggers]\nmaximized = \"explode\"\n\n[[app_rule]]\nprogram = \"game.exe\"\nwhen = \"focused\"\naction = \"lcd-off\"\n";
    std::fs::write(&path, typo).unwrap();
    let mut model = SettingsModel::load(&path);
    assert!(
        model.problem().is_some(),
        "the window says the file is wrong"
    );
    // Neither the window nor the tray (a fresh model) saves over it.
    let refused = model.set_trigger(Trigger::Audio, TriggerAction::Pause);
    assert!(refused.is_err_and(|why| why.contains("nothing was saved")));
    let refused = SettingsModel::load(&path).set_theme(&Target::Aio, "1796304118000_77aM");
    assert!(refused.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), typo, "untouched");
    // Fixed by hand, the next change keeps what was typed.
    std::fs::write(&path, typo.replace("explode", "stop")).unwrap();
    model
        .set_trigger(Trigger::Audio, TriggerAction::Pause)
        .unwrap();
    assert!(model.problem().is_none());
    let saved = Settings::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.triggers.maximized, TriggerAction::Stop);
    assert_eq!(saved.triggers.audio, TriggerAction::Pause);
    assert_eq!(saved.app_rules.len(), 1, "the hand-typed App Rule stays");
}

#[test]
fn the_trays_pause_holds_the_player_at_once_and_resume_lets_the_triggers_decide() {
    let (_dir, path) = scratch("hold");
    std::fs::write(
        &path,
        "debounce_ms = 5000
",
    )
    .unwrap();
    let signals = FakeSignals::default();
    let mut player = player(&path, &signals);
    assert_eq!(run_for(&mut player, 1), PlaybackState::Playing);

    player.set_hold(Some(TriggerAction::Pause));
    assert_eq!(
        {
            player.step().unwrap();
            player.playback_state()
        },
        PlaybackState::Paused,
        "a click is followed without waiting out the 5 s debounce"
    );
    assert_eq!(player.reason(), "tray -> pause");

    // A stronger Trigger still wins over the tray's Pause.
    signals.set(|pc| pc.display_asleep = true);
    assert_eq!(run_for(&mut player, 6), PlaybackState::LcdOff);
    signals.set(|pc| pc.display_asleep = false);
    assert_eq!(run_for(&mut player, 6), PlaybackState::Paused);

    player.set_hold(None);
    assert_eq!(
        {
            player.step().unwrap();
            player.playback_state()
        },
        PlaybackState::Playing
    );
}

#[test]
fn the_default_brightness_is_sent_when_the_player_starts() {
    // The LCD keeps the last level it was given, maybe the Vendor App's.
    let (_dir, path) = scratch("first-brightness");
    let signals = FakeSignals::default();
    SettingsModel::load(&path);
    let mut player = player(&path, &signals);
    run_for(&mut player, 1);
    let (lcd, _) = player.into_parts();
    let wanted = encode_command(Command::SetBacklight, &[100]);
    let sent = lcd
        .into_transport()
        .events
        .into_iter()
        .any(|e| matches!(e, Event::Write(bytes) if bytes == wanted));
    assert!(sent, "the LCD was given the default level");
}

/// The window edits the AIO LCD: where a `[[lcd]]` table of its own says a
/// value, the edit goes there, and no other LCD's table changes.
#[test]
fn an_edit_goes_to_the_table_the_aio_lcds_value_comes_from() {
    let (_dir, path) = scratch("own-table");
    let fan = "[[lcd]]\nuid = \"FAN\"\ntheme = \"F\"\nbrightness = 30\n";
    let text = format!("theme = \"TOP\"\n[[lcd]]\nuid = \"TEST\"\nbrightness = 70\n{fan}");
    std::fs::write(&path, text).unwrap();
    let mut model = SettingsModel::load(&path).for_aio(Some("TEST".into()));
    assert_eq!(
        (model.aio().theme, model.aio().brightness),
        (Some("TOP".into()), 70)
    );

    model.set_theme(&Target::Aio, "NEW").unwrap();
    model.set_brightness(&Target::Aio, 55).unwrap();
    let saved = Settings::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let aio = saved.for_lcd(LcdKind::Aio, "TEST").unwrap();
    assert_eq!((aio.theme.as_deref(), aio.brightness), (Some("NEW"), 55));
    let fan = saved.for_lcd(LcdKind::Fan, "FAN").unwrap();
    assert_eq!((fan.theme.as_deref(), fan.brightness), (Some("F"), 30));
}

/// The file with the AIO LCD's Theme and two fans' tables.
const TWO_FANS: &str = "theme = \"TOP\"\nbrightness = 80\n\
    [[lcd]]\nuid = \"F1\"\ntheme = \"A\"\nrotation = 178\n\
    [[lcd]]\nuid = \"F2\"\n";

fn saved(path: &Path) -> Settings {
    Settings::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn an_edit_of_a_fan_changes_its_table_and_nothing_else() {
    let (_dir, path) = scratch("fan");
    std::fs::write(&path, TWO_FANS).unwrap();
    let mut model = SettingsModel::load(&path).for_aio(Some("TEST".into()));
    let second = Target::Fan("F2".into());
    let before = model.of(&second).unwrap();
    assert_eq!((before.theme, before.brightness), (None, 100));

    model.set_theme(&second, "B").unwrap();
    model.set_brightness(&second, 35).unwrap();
    model.set_rotation(&second, -5).unwrap();
    let after = saved(&path);
    let fan = after.for_lcd(LcdKind::Fan, "F2").unwrap();
    assert_eq!((fan.theme.as_deref(), fan.brightness), (Some("B"), 35));
    assert_eq!(fan.rotation.degrees(), 355);
    let first = Settings::parse(TWO_FANS).unwrap();
    assert_eq!(after.lcds[0], first.lcds[0]);
    assert_eq!(
        (after.theme.as_deref(), after.brightness),
        (Some("TOP"), 80)
    );
}

#[test]
fn an_edit_of_a_fan_whose_table_is_gone_is_refused() {
    let (_dir, path) = scratch("gone");
    std::fs::write(&path, TWO_FANS).unwrap();
    let mut model = SettingsModel::load(&path);
    let gone = Target::Fan("F9".into());
    assert_eq!(model.of(&gone), None);
    assert!(model.set_theme(&gone, "B").is_err());
    assert!(model.set_rotation(&gone, 5).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), TWO_FANS);
}

#[test]
fn the_aio_lcd_gets_a_table_only_once_it_is_turned() {
    let (_dir, path) = scratch("turn-aio");
    std::fs::write(&path, TWO_FANS).unwrap();
    assert!(SettingsModel::load(&path)
        .set_rotation(&Target::Aio, 180)
        .is_err_and(|why| why.contains("Connect")));

    let mut model = SettingsModel::load(&path).for_aio(Some("TEST".into()));
    model.set_rotation(&Target::Aio, 0).unwrap();
    assert_eq!(saved(&path).lcds.len(), 2);
    model.set_rotation(&Target::Aio, 180).unwrap();
    model.set_theme(&Target::Aio, "NEW").unwrap();
    let after = saved(&path);
    // Last, so the fans keep their numbers.
    assert_eq!(after.lcds[2].uid, "TEST");
    assert_eq!((after.lcds[2].rotation, &after.lcds[2].theme), (180, &None));
    assert_eq!(after.theme.as_deref(), Some("NEW"));
    assert_eq!(model.aio().rotation.degrees(), 180);
}

#[test]
fn an_added_fan_plays_with_the_defaults_and_a_listed_one_is_left_alone() {
    let (_dir, path) = scratch("add");
    std::fs::write(&path, TWO_FANS).unwrap();
    let mut model = SettingsModel::load(&path);
    model.add_fans(&["F1".into(), "F3".into()]).unwrap();
    let after = saved(&path);
    let uids: Vec<_> = after.lcds.iter().map(|lcd| lcd.uid.as_str()).collect();
    assert_eq!(uids, ["F1", "F2", "F3"]);
    assert_eq!(after.lcds[0].rotation, 178);
    let new = after.for_lcd(LcdKind::Fan, "F3").unwrap();
    assert_eq!((new.theme, new.brightness), (None, 100));
}
