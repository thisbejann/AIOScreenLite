//! Issue #18: the 6.67" LCD is a phone panel with a camera hole at the
//! middle of its top edge (the left edge as mounted). The Vendor App draws
//! Themes below a black margin there; the `hide_camera_hole` setting picks
//! that or the whole panel.

mod common;

use aioscreen_lcd::Screen;
use aioscreen_player::{mask_unseen, panel_marks, to_panel, Settings};
use common::*;
use image::{Rgb, RgbImage};

const WHITE: Rgb<u8> = Rgb([255, 255, 255]);
const RED: Rgb<u8> = Rgb([255, 0, 0]);

/// The frame the LCD gets for `canvas`, with `settings`' layout.
fn frame(canvas: RgbImage, settings: &Settings) -> RgbImage {
    let lcd = connected_lcd();
    let info = lcd.info();
    to_panel(canvas, info, settings.screen(info), 100)
}

/// A white Theme canvas at the size the LCD draws Themes.
fn white_canvas() -> RgbImage {
    let (w, h) = connected_lcd().info().canvas_size();
    RgbImage::from_pixel(w, h, WHITE)
}

fn white_frame(settings: &Settings) -> RgbImage {
    frame(white_canvas(), settings)
}

fn dark(frame: &RgbImage, x: u32, y: u32) -> bool {
    frame.get_pixel(x, y).0.iter().all(|&c| c < 8)
}

fn red(frame: &RgbImage, x: u32, y: u32) -> bool {
    let [r, g, b] = frame.get_pixel(x, y).0;
    r > 200 && g < 60 && b < 60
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
    // 55 px corners where the picture meets the margin. The far end runs
    // off the panel, so its corners stay square, as in the Vendor App.
    for (x, y) in [(0, 59), (539, 59)] {
        assert!(dark(&frame, x, y), "corner ({x}, {y}) is rounded off");
    }
    for (x, y) in [(55, 59), (0, 114), (0, 1199), (539, 1199)] {
        assert!(!dark(&frame, x, y), "({x}, {y}) shows the picture");
    }
}

#[test]
fn the_margin_moves_the_theme_without_shrinking_it() {
    // The Theme's left column and a column 100 px in, marked red. Its left
    // edge lies on the panel's top edge, where the margin is.
    let mut canvas = white_canvas();
    let (w, h) = canvas.dimensions();
    for y in 0..h {
        canvas.put_pixel(100, y, RED);
        canvas.put_pixel(w - 1, y, RED);
    }
    let frame = frame(canvas, &Settings::default());
    // Same scale, 59 px further down the panel: Theme column 100 is frame
    // row 159, so widgets keep their places across the Theme (they moved
    // when the Theme was squeezed into the space left beside the margin).
    for x in [60, 270, 480] {
        assert!(red(&frame, x, 159), "({x}, 159) is the Theme's column 100");
        assert!(!red(&frame, x, 100), "({x}, 100) is not");
    }
    // The Theme's last 59 columns run off the panel's far end.
    for y in 1140..1200 {
        assert!(
            !red(&frame, 270, y),
            "row {y} is not the Theme's last column"
        );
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

#[test]
fn masking_a_canvas_hides_exactly_what_the_panel_does_not_show() {
    let lcd = connected_lcd();
    let info = lcd.info();
    let settings = Settings::default();
    let screen = settings.screen(info).expect("a panel with a camera hole");
    let masked = mask_unseen(white_canvas(), info, screen);
    assert_eq!(masked.dimensions(), info.canvas_size(), "nothing moves");
    let lit = |image: &RgbImage| image.pixels().filter(|p| p.0[0] > 0).count();
    // Every pixel left is one the panel shows, and none it shows is gone.
    let shown = lit(&white_frame(&settings));
    assert_eq!(lit(&masked), shown);
    assert_eq!(lit(&frame(masked, &settings)), shown);
}

#[test]
fn the_marks_are_the_strip_the_mask_blacks_out_and_the_margin_is_across_from_it() {
    let lcd = connected_lcd();
    let mut info = lcd.info().clone();
    let settings = Settings::default();
    let screen = settings.screen(&info).expect("a panel with a camera hole");
    for angle in [0, 90, 180, 270] {
        info.angle = angle;
        let (w, h) = info.canvas_size();
        let white = RgbImage::from_pixel(w, h, WHITE);
        let masked = mask_unseen(white, &info, screen);
        let marks = panel_marks(&info, screen);
        // The middle of each edge, clear of the rounded corners.
        for (x, y) in [(w / 2, 0), (w / 2, h - 1), (0, h / 2), (w - 1, h / 2)] {
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let cut = marks.cut;
            let inside = px > cut.left
                && px < cut.left + cut.width
                && py > cut.top
                && py < cut.top + cut.height;
            assert_eq!(dark(&masked, x, y), inside, "angle {angle} at {x},{y}");
        }
        // The margin is outside the canvas, on the other side from the cut.
        let (hx, hy) = marks.hole;
        let off = hx < 0.0 || hy < 0.0 || hx > f64::from(w) || hy > f64::from(h);
        assert!(off, "angle {angle}: the hole at {hx},{hy}");
        let across = (
            f64::from(w) - (marks.cut.left + marks.cut.width / 2.0),
            f64::from(h) - (marks.cut.top + marks.cut.height / 2.0),
        );
        let toward = |a: f64, b: f64, mid: f64| (a - mid) * (b - mid) >= 0.0;
        assert!(
            toward(hx, across.0, f64::from(w) / 2.0) && toward(hy, across.1, f64::from(h) / 2.0),
            "angle {angle}: the hole is not across from the cut"
        );
    }
}

/// A canvas whose every pixel says where it came from.
fn numbered_canvas(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        Rgb([
            (x % 256) as u8,
            (y % 256) as u8,
            (x / 256 * 16 + y / 256) as u8,
        ])
    })
}

/// Issue #51: turning the canvas for the panel's mounting, the margin and
/// the dimming put each canvas pixel exactly where the panel expects it, at
/// every mounting angle.
#[test]
fn each_canvas_pixel_lands_where_the_mounting_puts_it() {
    let (cw, ch) = (300, 140);
    let canvas = numbered_canvas(cw, ch);
    let base = connected_lcd().info().clone();
    let screens = [
        None,
        Some(Screen {
            margin_top: 59,
            corner_radius: 55,
        }),
    ];
    for angle in [0, 90, 180, 270] {
        for screen in screens {
            let info = aioscreen_lcd::DeviceInfo {
                angle,
                ..base.clone()
            };
            let frame = to_panel(canvas.clone(), &info, screen, 100);
            let (fw, fh) = if angle % 180 == 0 { (cw, ch) } else { (ch, cw) };
            assert_eq!(frame.dimensions(), (fw, fh), "angle {angle}");
            let (m, r) = screen.map_or((0, 0), |s| (s.margin_top, s.corner_radius));
            for y in 0..fh {
                for x in 0..fw {
                    let got = frame.get_pixel(x, y).0;
                    if y < m {
                        assert_eq!(got, [0, 0, 0], "margin at {x},{y}, angle {angle}");
                        continue;
                    }
                    let ty = y - m;
                    // The rounded corners are checked by the tests above.
                    if ty < r && (x < r || x >= fw - r) {
                        continue;
                    }
                    let (sx, sy) = match angle {
                        90 => (ty, ch - 1 - x),
                        180 => (cw - 1 - x, ch - 1 - ty),
                        270 => (cw - 1 - ty, x),
                        _ => (x, ty),
                    };
                    let want = canvas
                        .get_pixel(sx, sy)
                        .0
                        .map(|v| (f32::from(v) * 0.8) as u8);
                    assert_eq!(
                        got, want,
                        "pixel {x},{y} at angle {angle}, screen {screen:?}"
                    );
                }
            }
        }
    }
}
