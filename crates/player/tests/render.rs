//! Render regression tests: golden-image snapshots compared with a small
//! tolerance. Run with `UPDATE_GOLDEN=1` to rewrite them after an intended
//! change, then look at the images before committing.

mod common;

use aioscreen_player::fake::FakeSensors;
use aioscreen_player::{load_scene, LocalTime, NoSensors, SensorSource, StaticBackdrop};
use common::*;
use image::RgbImage;

const SIZE: (u32, u32) = (1200, 540);

fn assert_golden(name: &str, actual: &RgbImage) {
    let path = manifest(&format!("tests/golden/{name}.png"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        actual.save(&path).unwrap();
    }
    let expected = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run with UPDATE_GOLDEN=1", path.display()))
        .to_rgb8();
    assert_eq!(expected.dimensions(), actual.dimensions(), "{name}: size");
    // Tolerate anti-aliasing noise: a pixel counts as different when a channel
    // is off by more than 12, and at most 0.1% of pixels may differ.
    let differing = expected
        .pixels()
        .zip(actual.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > 12))
        .count();
    let allowed = expected.pixels().len() / 1000;
    assert!(
        differing <= allowed,
        "{name}: {differing} pixels differ (allowed {allowed}); see tests/golden"
    );
}

fn render(label: &str, sensors: &mut dyn SensorSource, time: LocalTime) -> RgbImage {
    let theme = theme(label);
    let renderer = renderer(&theme);
    let backdrop = load_scene(&theme, &library(), SIZE).unwrap();
    renderer.draw(&backdrop.0, &renderer.texts(&time, sensors))
}

fn afternoon() -> LocalTime {
    LocalTime::new(2026, 12, 11, 15, 7, 9)
}

#[test]
/// Issue #16: x, y, width and height crop the picture; the crop fills the
/// LCD, as in the Vendor App's own preview.
fn a_static_image_theme_is_its_crop_window_filling_the_canvas() {
    // Space has no widgets: the frame is the Background alone.
    assert_golden("space", &render("Space", &mut NoSensors, afternoon()));
}

#[test]
fn the_clock_widget_styles_of_a_real_theme() {
    // WatchingUniverse: a large right-aligned "h:mm" and a small "A", both
    // with a text shadow, among labels and readings that show "--".
    assert_golden(
        "watching_universe_clock",
        &render("WatchingUniverse", &mut NoSensors, afternoon()),
    );
}

#[test]
fn readings_are_drawn_in_the_themes_own_styling() {
    let mut sensors = FakeSensors::with("cpuLayout_temperature", 61.4);
    sensors.0.insert("cpuLayout_utilization".into(), 7.0);
    sensors.0.insert("memLayout_used".into(), 13.46);
    assert_golden(
        "watching_universe_readings",
        &render("WatchingUniverse", &mut sensors, afternoon()),
    );
}

#[test]
fn scaled_widgets_keep_their_editor_scale() {
    // Yamamoto's two temperatures are 24 px text scaled up about 9.5 times.
    // Its video Background is not drawn here, only its widgets over black.
    let theme = theme("Yamamoto");
    let renderer = renderer(&theme);
    let black = StaticBackdrop(RgbImage::new(SIZE.0, SIZE.1));
    let mut sensors = FakeSensors::with("cpuLayout_temperature", 48.0);
    sensors.0.insert("graphics_temperature".into(), 55.0);
    let texts = renderer.texts(&afternoon(), &mut sensors);
    assert_golden("yamamoto_widgets", &renderer.draw(&black.0, &texts));
}

#[test]
fn every_sensor_widget_kind_a_theme_uses_is_drawn() {
    // CPU and GPU temperature, both loads, GPU power, memory use, used and
    // total, as the live readers report them (GB, percent, watts).
    let mut sensors = FakeSensors::default();
    for (source, value) in [
        ("cpuLayout_temperature", 61.4),
        ("cpuLayout_utilization", 7.0),
        ("graphics_temperature", 43.0),
        ("graphics_utilization", 12.0),
        ("graphics_powerDraw", 40.0),
        ("memLayout_utilization", 42.0),
        ("memLayout_used", 13.46),
        ("memLayout_total", 32.0),
    ] {
        sensors.0.insert(source.into(), value);
    }
    assert_golden(
        "watching_universe_all_sensors",
        &render("WatchingUniverse", &mut sensors, afternoon()),
    );
}

#[test]
fn a_video_frame_from_the_cache_has_the_widgets_composited_on_it() {
    // A diagonal gradient through the Frame Cache's JPEG, then the widgets of
    // WatchingUniverse drawn on it, as the player does for each video frame.
    use aioscreen_player::{encode_jpeg, FrameCache, FrameCacheWriter, VideoBackdrop};
    use std::time::Duration;
    let gradient = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
        image::Rgb([(x * 255 / SIZE.0) as u8, (y * 255 / SIZE.1) as u8, 140])
    });
    let dir = std::env::temp_dir().join(format!("aioscreen-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut writer = FrameCacheWriter::create(&dir, 30).unwrap();
    writer
        .push(&encode_jpeg(&gradient, 200 * 1024).unwrap())
        .unwrap();
    writer.finish().unwrap();
    let mut backdrop = VideoBackdrop::new(FrameCache::open(&dir).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let theme = theme("WatchingUniverse");
    let renderer = renderer(&theme);
    let texts = renderer.texts(&afternoon(), &mut NoSensors);
    let (picture, _) = aioscreen_player::Backdrop::frame(&mut backdrop, Duration::ZERO);
    assert_golden("video_frame_widgets", &renderer.draw(picture, &texts));
}
