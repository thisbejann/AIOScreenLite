//! Issue #18: the 6.67" LCD is a phone panel with a camera hole at the
//! middle of its top edge (the left edge as mounted). The Vendor App draws
//! Themes below a black margin there; the `hide_camera_hole` setting picks
//! that or the whole panel.

mod common;

use aioscreen_player::{to_panel, Settings};
use common::*;
use image::{Rgb, RgbImage};

const WHITE: Rgb<u8> = Rgb([255, 255, 255]);

/// The frame the LCD gets for an all-white Theme, with `settings`' layout.
fn white_frame(settings: &Settings) -> RgbImage {
    let lcd = connected_lcd();
    let info = lcd.info();
    let (w, h) = info.canvas_size(settings.screen(info));
    to_panel(RgbImage::from_pixel(w, h, WHITE), info, 100)
}

fn dark(frame: &RgbImage, x: u32, y: u32) -> bool {
    frame.get_pixel(x, y).0.iter().all(|&c| c < 8)
}

#[test]
fn by_default_the_camera_hole_falls_on_a_black_margin_with_rounded_corners() {
    let settings = Settings::default();
    assert!(
        settings.hide_camera_hole,
        "the Vendor App's layout is the default"
    );
    let frame = white_frame(&settings);
    assert_eq!(
        frame.dimensions(),
        (540, 1200),
        "the wire size is unchanged"
    );
    // The camera hole is at the middle of the frame's first rows.
    for y in 0..59 {
        for x in [0, 135, 270, 405, 539] {
            assert!(dark(&frame, x, y), "({x}, {y}) is in the margin");
        }
    }
    assert!(!dark(&frame, 270, 59), "the picture starts right below it");
    // 55 px corners on the picture, the margin's side and the far side.
    for (x, y) in [(0, 59), (539, 59), (0, 1199), (539, 1199)] {
        assert!(dark(&frame, x, y), "corner ({x}, {y}) is rounded off");
    }
    for (x, y) in [(55, 59), (0, 114), (484, 1199), (539, 1144)] {
        assert!(!dark(&frame, x, y), "({x}, {y}) is past the curve");
    }
}

#[test]
fn turned_off_the_theme_uses_the_whole_panel() {
    let settings = Settings {
        hide_camera_hole: false,
        ..Settings::default()
    };
    let frame = white_frame(&settings);
    assert_eq!(frame.dimensions(), (540, 1200));
    for (x, y) in [(0, 0), (270, 10), (539, 0), (0, 1199), (539, 1199)] {
        assert!(!dark(&frame, x, y), "({x}, {y}) shows the picture");
    }
}

#[test]
fn the_setting_round_trips_through_the_settings_file() {
    let off = Settings {
        hide_camera_hole: false,
        ..Settings::default()
    };
    let text = toml::to_string(&off).unwrap();
    assert!(text.contains("hide_camera_hole = false"), "{text}");
    assert_eq!(Settings::parse(&text).unwrap(), off);
    // Files saved before the setting existed keep the Vendor App's layout.
    assert!(Settings::parse("").unwrap().hide_camera_hole);
}
