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
    renderer.draw(&backdrop.0, &renderer.samples(&time, sensors))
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
    let texts = renderer.samples(&afternoon(), &mut sensors);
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
    let texts = renderer.samples(&afternoon(), &mut NoSensors);
    let (picture, _) = aioscreen_player::Backdrop::frame(&mut backdrop, Duration::ZERO);
    assert_golden("video_frame_widgets", &renderer.draw(picture, &texts));
}

/// A 400×100 Theme holding one 200×20 bar at (100, 40), drawn at its own
/// size over black: the bar's pixels are known exactly.
fn bar_frame(extra: &str, reading: Option<f64>) -> RgbImage {
    use aioscreen_player::{FontBook, Renderer};
    let json = format!(
        r#"{{"id":"t","deviceWidth":400,"deviceHeight":100,"children":[
            {{"type":"progress","children":{{"dataSource":"memLayout_utilization",
              "x":100,"y":40,"width":200,"height":20,"borderRadius":10,"dataRange":[0,100],
              "trailColor":"255,255,255,0.5","borderBgColor":["255,0,0,1","0,0,255,1"],
              "borderBgType":"normal"
              {extra}}}}}]}}"#
    );
    let theme = aioscreen_theme::parse_theme(&json).unwrap();
    let renderer = Renderer::new(&theme, 400, &mut FontBook::new(vec![]));
    let mut sensors = FakeSensors::default();
    if let Some(value) = reading {
        sensors.0.insert("memLayout_utilization".into(), value);
    }
    let samples = renderer.samples(&afternoon(), &mut sensors);
    renderer.draw(&RgbImage::new(400, 100), &samples)
}

fn rgb(frame: &RgbImage, x: u32, y: u32) -> [u8; 3] {
    frame.get_pixel(x, y).0
}

#[test]
fn a_bar_fills_its_share_with_the_gradient_over_its_trail() {
    let half = bar_frame("", Some(50.0));
    // The gradient runs over the whole bar: near the left end it is red,
    // at the middle (where a half-full fill ends) half red, half blue.
    assert_eq!(rgb(&half, 110, 50), [242, 0, 13]);
    assert_eq!(rgb(&half, 198, 50), [129, 0, 126]);
    // Past the fill: the trail, white at half opacity over black.
    assert_eq!(rgb(&half, 250, 50), [128, 128, 128]);
    // Rounded corners and the outside stay as they were.
    assert_eq!(rgb(&half, 100, 40), [0, 0, 0]);
    assert_eq!(rgb(&half, 90, 50), [0, 0, 0]);
    assert_eq!(rgb(&half, 200, 61), [0, 0, 0]);

    let over = bar_frame("", Some(150.0));
    assert_eq!(rgb(&over, 289, 50), [13, 0, 242], "clamped to full");
}

#[test]
fn a_bar_with_no_reading_shows_its_trail_only() {
    let empty = bar_frame("", None);
    assert_eq!(rgb(&empty, 110, 50), [128, 128, 128]);
    assert_eq!(rgb(&empty, 250, 50), [128, 128, 128]);
}

#[test]
fn a_bar_border_is_drawn_inside_its_box() {
    let framed = bar_frame(r#","borderWidth":2,"borderColor":"0,255,0,1""#, Some(50.0));
    assert_eq!(rgb(&framed, 200, 40), [0, 255, 0]);
    assert_eq!(rgb(&framed, 200, 59), [0, 255, 0]);
    assert_eq!(rgb(&framed, 250, 50), [128, 128, 128]);
}

#[test]
fn a_cut_bar_lights_whole_steps_and_leaves_gaps_between_them() {
    // Cells are (200 - 20) / 10 = 18 px wide, 2 px apart, from x = 100.
    // 44 % lights round(4.4) = 4 cells.
    let cut = bar_frame(r#","borderBgType":"cut","borderRadius":0"#, Some(44.0));
    assert_eq!(rgb(&cut, 105, 50), [255, 0, 0], "first cell, opaque red");
    assert_eq!(rgb(&cut, 165, 50), [179, 0, 0], "fourth cell, red at 0.7");
    assert_eq!(
        rgb(&cut, 118, 50),
        [0, 0, 0],
        "gap: no trail behind the cells"
    );
    assert_eq!(rgb(&cut, 185, 50), [128, 128, 128], "fifth cell, unlit");
    assert_eq!(rgb(&cut, 285, 50), [128, 128, 128], "last cell, unlit");
}

#[test]
fn a_bar_scaled_unevenly_keeps_both_scale_axes() {
    // scale [0.5, 2]: the 200×20 bar becomes 100×40 about its centre
    // (200, 50), so it spans x 150..250 and y 30..70.
    use aioscreen_player::{FontBook, Renderer};
    let json = r#"{"id":"t","deviceWidth":400,"deviceHeight":100,"children":[
        {"type":"progress","scale":[0.5,2],"children":{"dataSource":"m",
          "x":100,"y":40,"width":200,"height":20,"dataRange":[0,100],
          "trailColor":"255,255,255,1","borderBgType":"single","borderBgColor":["255,0,0,1"]}}]}"#;
    let theme = aioscreen_theme::parse_theme(json).unwrap();
    let renderer = Renderer::new(&theme, 400, &mut FontBook::new(vec![]));
    let frame = renderer.draw(
        &RgbImage::new(400, 100),
        &renderer.samples(&afternoon(), &mut NoSensors),
    );
    assert_eq!(rgb(&frame, 200, 31), [255, 255, 255]);
    assert_eq!(rgb(&frame, 200, 68), [255, 255, 255]);
    assert_eq!(rgb(&frame, 200, 28), [0, 0, 0]);
    assert_eq!(rgb(&frame, 151, 50), [255, 255, 255]);
    assert_eq!(rgb(&frame, 148, 50), [0, 0, 0]);
}

#[test]
/// Issue #28: fonts are found by family name. The fixture's Source Code Pro
/// lives in SourceCodePro-VariableFont_wght.ttf, and bold sets its weight axis.
fn a_family_found_only_by_name_is_drawn_in_its_own_face_and_weight() {
    let item = |y: u32, text: &str, style: &str| {
        format!(
            r#"{{"type":"text","children":{{"x":20,"y":{y},"text":"{text}","fontSize":40,
              "fontFamily":"\"Source Code Pro\"","color":"255,255,255,1","fontStyle":[{style}]}}}}"#
        )
    };
    let json = format!(
        r#"{{"id":"t","deviceWidth":600,"deviceHeight":140,"children":[{},{}]}}"#,
        item(10, "Source Code Pro 0123", ""),
        item(70, "Source Code Pro bold", r#""bold""#),
    );
    let theme = aioscreen_theme::parse_theme(&json).unwrap();
    let renderer = aioscreen_player::Renderer::new(&theme, 600, &mut fonts());
    let samples = renderer.samples(&afternoon(), &mut NoSensors);
    assert_golden(
        "font_by_family_name",
        &renderer.draw(&RgbImage::new(600, 140), &samples),
    );
}

/// The top of a fixed text's box and of its ink, in a font whose line gap is
/// `gap` thousandths of its size: the fixture's Source Code Pro, changed.
fn text_tops(gap: i16) -> (f64, u32) {
    let mut font = std::fs::read(manifest(
        "tests/fixtures/fonts/SourceCodePro-VariableFont_wght.ttf",
    ))
    .unwrap();
    let entry = (12..)
        .step_by(16)
        .find(|&at| &font[at..at + 4] == b"OS/2")
        .unwrap();
    let os2 = u32::from_be_bytes(font[entry + 8..entry + 12].try_into().unwrap()) as usize;
    font[os2 + 72..os2 + 74].copy_from_slice(&gap.to_be_bytes());
    let dir = std::env::temp_dir().join(format!("aioscreen-gap-{gap}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gap.ttf"), font).unwrap();

    let json = r#"{"id":"t","deviceWidth":300,"deviceHeight":200,"children":[
        {"type":"text","scale":[1.5,1.5],"children":{"x":50,"y":50,"text":"HHH","fontSize":40,
          "fontFamily":"Source Code Pro","color":"255,255,255,1"}}]}"#;
    let theme = aioscreen_theme::parse_theme(json).unwrap();
    let mut fonts = aioscreen_player::FontBook::new(vec![dir.clone()]);
    let renderer = aioscreen_player::Renderer::new(&theme, 300, &mut fonts);
    std::fs::remove_dir_all(&dir).unwrap();
    let samples = renderer.samples(&afternoon(), &mut NoSensors);
    let frame = renderer.draw(&RgbImage::new(300, 200), &samples);
    let ink = frame.enumerate_pixels().find(|(_, _, p)| p.0[0] > 128);
    (renderer.bounds(&samples)[0].top, ink.unwrap().1)
}

#[test]
/// Issue #65: the Vendor App's lines are as high as the font asks, line gap
/// included, so a fixed text sits half the gap lower than its letters alone.
fn a_fixed_text_and_its_box_sit_half_the_line_gap_lower() {
    let (box_top, ink_top) = text_tops(0);
    let (gap_box_top, gap_ink_top) = text_tops(1257);
    // The font's lines are 1257 thousandths high, and drawn 40 pixels high.
    assert!((gap_box_top - box_top - 20.0).abs() < 0.01);
    assert_eq!(gap_ink_top - ink_top, 20);
}
