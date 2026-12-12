//! Integration tests through the player core seam: a fake LCD, a fake clock
//! and scripted sensors in, what reached the LCD out.

mod common;

use std::time::Duration;

use aioscreen_player::fake::{FakeClock, FakeSensors};
use aioscreen_player::{load_scene, LocalTime, NoSensors, Player, PlayerError, SensorSource};
use common::*;

/// A clock at 10:58:30 on a Friday.
fn clock() -> FakeClock {
    FakeClock::starting_at(LocalTime::new(2026, 12, 11, 10, 58, 30))
}

fn player<S: SensorSource>(
    label: &str,
    sensors: S,
) -> Player<aioscreen_lcd::fake::FakeTransport, S, FakeClock> {
    let theme = theme(label);
    let lcd = connected_lcd();
    let backdrop = load_scene(&theme, &library(), lcd.info().frame_size()).unwrap();
    Player::new(lcd, renderer(&theme), Box::new(backdrop), sensors, clock())
}

fn run_for(
    player: &mut Player<aioscreen_lcd::fake::FakeTransport, impl SensorSource, FakeClock>,
    seconds: u64,
) {
    player
        .run(|clock| aioscreen_player::Clock::monotonic(clock) < Duration::from_secs(seconds))
        .unwrap();
}

#[test]
fn a_static_theme_sends_one_frame_then_only_keep_alives() {
    let mut player = player("Space", NoSensors);
    run_for(&mut player, 600);
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert_eq!(frames(&sent), 1, "ten idle minutes cost one frame");
    // The backlight level once, entering Live Mode, then a keep-alive for each
    // of the remaining 599 seconds.
    assert!(matches!(sent[0], Sent::Command(_)), "{:?}", sent[0]);
    assert_eq!(sent[1], Sent::Live);
    assert!(matches!(sent[2], Sent::Frame(_)));
    assert!(sent[3..].iter().all(|s| *s == Sent::Live));
    assert_eq!(sent.len(), 3 + 599);
}

#[test]
fn a_clock_widget_sends_a_new_frame_only_when_its_text_changes() {
    // WatchingUniverse shows "h:mm" and "A". From 10:58:30, two minutes pass:
    // 10:58 on start, 10:59 and 11:00 after.
    let mut player = player("WatchingUniverse", NoSensors);
    run_for(&mut player, 120);
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert_eq!(frames(&sent), 3);
}

#[test]
fn the_first_frame_is_sent_at_once_and_it_is_a_valid_lcd_frame() {
    let mut player = player("WatchingUniverse", NoSensors);
    player.tick().unwrap();
    let (lcd, _) = player.into_parts();
    let max = lcd.info().max_frame_bytes();
    let sent = sent(&lcd.into_transport());
    let Some(Sent::Frame(jpeg)) = sent.iter().find(|s| matches!(s, Sent::Frame(_))) else {
        panic!("no frame was sent: {sent:?}");
    };
    assert!(
        jpeg.len() <= max,
        "{} bytes over the {max} budget",
        jpeg.len()
    );
    let image = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((image.width(), image.height()), (1200, 540));
}

/// Reads 40 degrees, then 41 from the third read on.
struct WarmingSensors(u32);

impl SensorSource for WarmingSensors {
    fn read(&mut self, source: &str) -> Option<f64> {
        (source == "cpuLayout_temperature").then(|| {
            self.0 += 1;
            if self.0 < 3 {
                40.0
            } else {
                41.0
            }
        })
    }
}

#[test]
fn a_changed_sensor_reading_sends_a_new_frame() {
    let mut player = player("WatchingUniverse", WarmingSensors(0));
    // Stay within one clock minute: 10:58:30 to 10:58:35.
    run_for(&mut player, 5);
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert_eq!(frames(&sent), 2, "40 on start, 41 once it warmed up");
}

#[test]
fn widgets_without_a_data_source_yet_show_dashes() {
    let theme = theme("WatchingUniverse");
    let renderer = renderer(&theme);
    let time = LocalTime::new(2026, 12, 11, 15, 7, 9);
    let texts = renderer.texts(&time, &mut NoSensors);
    assert!(texts.contains(&"--".to_owned()));
    assert!(texts.contains(&"3:07".to_owned()));
    assert!(texts.contains(&"PM".to_owned()));
    // Labels stay as written.
    assert!(texts.contains(&"CPU".to_owned()));

    let texts = renderer.texts(&time, &mut FakeSensors::with("cpuLayout_temperature", 61.4));
    assert!(texts.contains(&"61°C".to_owned()));
    assert!(
        texts.contains(&"--".to_owned()),
        "other sources are still unbuilt"
    );
}

#[test]
fn a_video_theme_is_refused_with_a_clear_message() {
    let theme = theme("Yamamoto");
    let err = load_scene(&theme, &library(), (1200, 540)).err().unwrap();
    assert!(matches!(err, PlayerError::Unsupported(_)));
    assert!(err.to_string().contains("video"));
}

#[test]
fn quitting_turns_the_lcd_off() {
    let mut player = player("Space", NoSensors);
    player.tick().unwrap();
    player.lcd_off().unwrap();
    let (lcd, _) = player.into_parts();
    let sent = sent(&lcd.into_transport());
    assert_eq!(sent.last(), Some(&Sent::Command(0x14)));
}
