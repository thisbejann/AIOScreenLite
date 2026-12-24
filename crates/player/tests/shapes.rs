//! `arc` and `block` Items (issue #58), drawn at their Theme's own size over
//! black, so what the Vendor App draws can be worked out for each pixel.

use aioscreen_player::fake::FakeSensors;
use aioscreen_player::{FontBook, LocalTime, Renderer, Rotation};
use aioscreen_theme::parse_theme;
use image::{Rgb, RgbImage};

const BLACK: [u8; 3] = [0, 0, 0];
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
/// The trail, "0,0,255,0.4", over black.
const TRAIL: [u8; 3] = [0, 0, 102];

fn renderer(items: &str) -> Renderer {
    let json = format!(r#"{{"id":"t","deviceWidth":200,"deviceHeight":200,"children":[{items}]}}"#);
    Renderer::new(
        &parse_theme(&json).unwrap(),
        200,
        &mut FontBook::new(vec![]),
    )
}

fn draw_on(renderer: &Renderer, background: &RgbImage, reading: Option<f64>) -> RgbImage {
    let mut sensors = FakeSensors::default();
    if let Some(value) = reading {
        sensors.0.insert("cpuLayout_temperature".into(), value);
    }
    let time = LocalTime::new(2026, 12, 24, 10, 0, 0);
    renderer.draw(background, &renderer.samples(&time, &mut sensors))
}

fn draw(items: &str, reading: Option<f64>) -> RgbImage {
    draw_on(&renderer(items), &RgbImage::new(200, 200), reading)
}

/// A 200×200 arc 20 px thick: its ring lies 80 to 100 px from (100, 100).
/// `extra` overrides the style, `item` adds to the Item.
fn arc_item(extra: &str, item: &str) -> String {
    let mut style = serde_json::json!({
        "dataSource": "cpuLayout_temperature", "x": 0, "y": 0, "width": 200, "height": 200,
        "rotate": 0, "dataRange": [0, 100], "strokeWidth": 10, "gapDegree": 0,
        "trailColor": "0,0,255,0.4", "borderBgType": "normal",
        "borderBgColor": ["255,0,0,1", "0,255,0,1"],
    });
    let extra: serde_json::Value = serde_json::from_str(&format!("{{{extra}}}")).unwrap();
    for (key, value) in extra.as_object().unwrap() {
        style[key] = value.clone();
    }
    format!(r#"{{"type":"arc","children":{style}{item}}}"#)
}

fn arc(extra: &str, reading: Option<f64>) -> RgbImage {
    draw(&arc_item(extra, ""), reading)
}

/// The colour on the middle of the ring, `degrees` clockwise from the top.
fn at(frame: &RgbImage, degrees: f64) -> [u8; 3] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (100.0 + 90.0 * sin, 100.0 - 90.0 * cos);
    frame.get_pixel(x as u32, y as u32).0
}

#[track_caller]
fn assert_near(actual: [u8; 3], expected: [u8; 3]) {
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 4),
        "{actual:?}, not {expected:?}"
    );
}

#[test]
fn an_arc_fills_clockwise_from_the_top_with_a_gradient_along_it() {
    let half = arc("", Some(50.0));
    // The gradient spans the whole ring: a quarter of the way it is a
    // quarter green, and the fill stops half-way through it.
    assert_near(at(&half, 2.0), [254, 1, 0]);
    assert_near(at(&half, 90.0), [191, 64, 0]);
    assert_near(at(&half, 177.0), [130, 125, 0]);
    // Past the fill: the track. The ends are flat.
    assert_near(at(&half, 183.0), TRAIL);
    assert_near(at(&half, 270.0), TRAIL);
    assert_near(at(&half, 357.0), TRAIL);
    // 20 px thick: nothing inside it or outside.
    for x in [100, 175, 179] {
        assert_eq!(half.get_pixel(x, 100).0, BLACK, "x {x}");
    }
    assert_near(half.get_pixel(181, 100).0, [191, 64, 0]);
    assert_near(half.get_pixel(198, 100).0, [191, 64, 0]);
    assert_eq!(half.get_pixel(199, 199).0, BLACK);
}

#[test]
fn an_arc_with_a_gap_starts_and_ends_beside_it_at_the_bottom() {
    // 90 degrees open: from 225 round the top to 135.
    let half = arc(r#""gapDegree":90"#, Some(50.0));
    assert_eq!(at(&half, 180.0), BLACK, "the gap");
    assert_eq!(at(&half, 222.0), BLACK, "a flat start");
    assert_eq!(at(&half, 138.0), BLACK, "a flat end");
    assert_near(at(&half, 228.0), [252, 3, 0]);
    // The fill's half is the top; the gradient is half-way there.
    assert_near(at(&half, 357.0), [130, 125, 0]);
    assert_near(at(&half, 3.0), TRAIL);
    assert_near(at(&half, 132.0), TRAIL);

    let full = arc(r#""gapDegree":90"#, Some(150.0));
    assert_near(at(&full, 132.0), [3, 252, 0]);
    assert_eq!(at(&full, 180.0), BLACK, "clamped to full");
}

#[test]
fn an_arc_with_no_reading_shows_its_empty_track() {
    for reading in [None, Some(0.0), Some(-5.0)] {
        for kind in ["normal", "single", "cut"] {
            let empty = arc(&format!(r#""borderBgType":"{kind}""#), reading);
            for degrees in [10.0, 90.0, 200.0, 340.0] {
                assert_near(at(&empty, degrees), TRAIL);
            }
        }
    }
}

#[test]
fn a_kept_arc_follows_its_reading_and_its_background() {
    let items = arc_item("", "");
    let (dark, light) = (
        RgbImage::from_pixel(200, 200, Rgb([0; 3])),
        RgbImage::from_pixel(200, 200, Rgb([200; 3])),
    );
    let kept = renderer(&items);
    for (background, reading) in [
        (&dark, Some(20.0)),
        (&light, Some(20.0)),
        (&light, Some(80.0)),
        (&dark, None),
    ] {
        let fresh = draw_on(&renderer(&items), background, reading);
        assert!(draw_on(&kept, background, reading) == fresh, "{reading:?}");
    }
}

#[test]
fn a_full_ring_has_no_seam() {
    let empty = arc("", None);
    let full = arc(r#""borderBgType":"single""#, Some(100.0));
    for x in 98..102 {
        assert_near(empty.get_pixel(x, 10).0, TRAIL);
        assert_near(full.get_pixel(x, 10).0, RED);
    }
}

#[test]
fn a_single_colour_arc_has_round_ends_unless_the_theme_says_flat() {
    // A round end reaches 10 px, 6.4 degrees, past the track's.
    let round = arc(r#""gapDegree":90,"borderBgType":"single""#, Some(50.0));
    assert_near(at(&round, 221.0), RED);
    assert_near(at(&round, 139.0), TRAIL);
    assert_eq!(at(&round, 216.0), BLACK);
    // The fill still ends at its share, its rounding included.
    assert_near(at(&round, 357.0), RED);
    assert_near(at(&round, 3.0), TRAIL);
    // On the ring's inner edge the end has already curved away.
    assert_near(round.get_pixel(97, 18).0, TRAIL);

    let flat = arc(
        r#""gapDegree":90,"borderBgType":"single","strokeLinecap":"butt""#,
        Some(50.0),
    );
    assert_eq!(at(&flat, 221.0), BLACK);
    assert_near(at(&flat, 228.0), RED);
    assert_near(flat.get_pixel(97, 18).0, RED);
}

#[test]
fn a_gradient_arc_with_round_ends_runs_its_colours_left_to_right() {
    let full = arc(r#""gapDegree":90,"strokeLinecap":"round""#, Some(100.0));
    assert_near(at(&full, 270.0), RED);
    assert_near(at(&full, 0.0), [128, 128, 0]);
    assert_near(at(&full, 90.0), GREEN);
    assert_ne!(at(&full, 221.0), BLACK, "a round start");
}

#[test]
fn a_cut_arc_lights_whole_steps_with_gaps_between_them() {
    // Ten steps of 36 degrees, each ending 4 px (2.5 degrees) early. 24 %
    // lights two of them, both in the first colour, opaque.
    let cut = arc(
        r#""borderBgType":"cut","borderBgColor":["255,0,0,0.5","0,255,0,1"]"#,
        Some(24.0),
    );
    assert_near(at(&cut, 1.0), RED);
    assert_near(at(&cut, 32.0), RED);
    assert_eq!(at(&cut, 34.8), BLACK, "a gap has no track behind it");
    assert_near(at(&cut, 38.0), RED);
    assert_near(at(&cut, 68.0), RED);
    assert_near(at(&cut, 75.0), TRAIL);
    assert_near(at(&cut, 355.0), TRAIL);
    assert_eq!(at(&cut, 358.8), BLACK);
}

#[test]
fn an_arc_is_turned_and_scaled_about_its_centre() {
    // Turned half-way round, the fill starts at the bottom.
    let turned = arc(r#""rotate":180"#, Some(25.0));
    assert_near(at(&turned, 182.0), [254, 1, 0]);
    assert_near(at(&turned, 267.0), [193, 62, 0]);
    assert_near(at(&turned, 273.0), TRAIL);
    assert_near(at(&turned, 178.0), TRAIL);

    // Half as wide and as high as it was: an ellipse, 10 px thick at the
    // sides and 20 at the top.
    let squeezed = draw(&arc_item("", r#","scale":[0.5,1]"#), None);
    let row: Vec<u32> = (0..200)
        .filter(|&x| squeezed.get_pixel(x, 100).0[2] > 50)
        .collect();
    assert_eq!(row, (50..60).chain(140..150).collect::<Vec<_>>());
    let column: Vec<u32> = (0..100)
        .filter(|&y| squeezed.get_pixel(100, y).0[2] > 50)
        .collect();
    assert_eq!(column, (0..20).collect::<Vec<_>>());
}

/// A 100×40 block at (50, 80).
fn block_item(extra: &str) -> String {
    let mut item = serde_json::json!({ "type": "block", "children": {
        "x": 50, "y": 80, "width": 100, "height": 40, "rotate": 0, "borderRadius": 0,
        "borderWidth": 0, "borderColor": "0,255,0,1", "borderStyle": "solid",
        "backgroundColor": ["255,0,0,1", "0,0,255,1"],
    }});
    let extra: serde_json::Value = serde_json::from_str(&format!("{{{extra}}}")).unwrap();
    for (key, value) in extra.as_object().unwrap() {
        item["children"][key] = value.clone();
    }
    item.to_string()
}

fn block(extra: &str) -> RgbImage {
    draw(&block_item(extra), None)
}

/// The pixels a frame has any light in: left, top, right, bottom.
fn extent(frame: &RgbImage) -> (u32, u32, u32, u32) {
    let lit = || frame.enumerate_pixels().filter(|(_, _, p)| p.0 != BLACK);
    (
        lit().map(|p| p.0).min().unwrap(),
        lit().map(|p| p.1).min().unwrap(),
        lit().map(|p| p.0).max().unwrap(),
        lit().map(|p| p.1).max().unwrap(),
    )
}

#[test]
fn a_block_is_a_box_in_its_first_colour() {
    let plain = block("");
    assert_eq!(extent(&plain), (50, 80, 149, 119));
    for (x, y) in [(50, 80), (149, 119), (100, 100)] {
        assert_eq!(plain.get_pixel(x, y).0, RED);
    }
    let faint = block(r#""backgroundColor":["255,0,0,0.4","0,0,255,1"]"#);
    assert_eq!(faint.get_pixel(100, 100).0, [102, 0, 0]);
}

#[test]
fn a_blocks_corners_are_rounded_and_its_border_is_inside() {
    let framed = block(r#""borderRadius":20,"borderWidth":4"#);
    assert_eq!(extent(&framed), (50, 80, 149, 119));
    assert_eq!(framed.get_pixel(52, 82).0, BLACK, "a corner");
    assert_eq!(framed.get_pixel(100, 81).0, GREEN);
    assert_eq!(framed.get_pixel(51, 100).0, GREEN);
    assert_eq!(framed.get_pixel(100, 85).0, RED);
    // A radius past half the height makes a pill, not a wreck.
    let pill = block(r#""borderRadius":250"#);
    assert_eq!(extent(&pill), (50, 80, 149, 119));
    assert_eq!(pill.get_pixel(54, 84).0, BLACK);
}

#[test]
fn a_block_can_be_a_gradient() {
    let right = block(r#""linearGradient":"to right""#);
    assert_near(right.get_pixel(51, 100).0, RED);
    assert_near(right.get_pixel(100, 81).0, [128, 0, 128]);
    assert_near(right.get_pixel(148, 100).0, BLUE);
    let down = block(r#""linearGradient":"to bottom""#);
    assert_near(down.get_pixel(51, 80).0, [252, 0, 3]);
    assert_near(down.get_pixel(51, 119).0, [3, 0, 252]);
    // A circle reaches the second colour at the corners.
    let circle = block(r#""linearGradient":"circle""#);
    assert_near(circle.get_pixel(100, 100).0, [253, 0, 2]);
    assert_near(circle.get_pixel(50, 80).0, [2, 0, 253]);
    assert_near(circle.get_pixel(149, 100).0, [19, 0, 236]);
}

#[test]
fn a_block_turns_about_its_centre_and_a_hairline_stays_faint() {
    assert_eq!(extent(&block(r#""rotate":90"#)), (80, 50, 119, 149));
    // Half a pixel high is half as bright, not a pixel at full strength.
    let hairline = block(r#""height":0.5,"y":100.25"#);
    assert_near(hairline.get_pixel(100, 100).0, [128, 0, 0]);
}

#[test]
fn a_theme_with_blocks_is_layered_as_the_vendor_app_does() {
    let red = r#""x":0,"y":0,"width":200,"height":200"#;
    let item = |colour: &str, more: &str| {
        let mut item: serde_json::Value = serde_json::from_str(&block_item(red)).unwrap();
        item["children"]["backgroundColor"] = serde_json::json!([colour]);
        let more: serde_json::Value = serde_json::from_str(&format!("{{{more}}}")).unwrap();
        for (key, value) in more.as_object().unwrap() {
            item[key] = value.clone();
        }
        item.to_string()
    };
    let top = |items: &[String]| draw(&items.join(","), None).get_pixel(100, 100).0;
    let (red, green, blue) = ("255,0,0,1", "0,255,0,1", "0,0,255,1");
    // The first of the list is on top, and `index` comes before the list.
    assert_eq!(top(&[item(red, ""), item(green, "")]), RED);
    assert_eq!(
        top(&[
            item(red, r#""index":2"#),
            item(green, r#""index":3"#),
            item(blue, r#""index":0"#)
        ]),
        BLUE
    );
    // A group's Items take the group's place.
    let group = r#"{"type":"group","id":"g","index":1,"children":{}}"#.to_owned();
    assert_eq!(
        top(&[
            item(red, r#""index":0,"parentId":"g""#),
            item(green, r#""index":0"#),
            group.clone()
        ]),
        GREEN
    );
    assert_eq!(
        top(&[
            item(red, r#""index":9,"parentId":"g""#),
            item(green, r#""index":5"#),
            group
        ]),
        RED
    );
}

#[test]
fn a_theme_without_arcs_or_blocks_keeps_its_order() {
    let bar = |colour: &str, index: u32| {
        format!(
            r#"{{"type":"progress","index":{index},"children":{{"x":0,"y":0,"width":200,"height":200,"trailColor":"{colour}"}}}}"#
        )
    };
    let items = [bar("255,0,0,1", 0), bar("0,255,0,1", 1)].join(",");
    assert_eq!(draw(&items, None).get_pixel(100, 100).0, GREEN);
}

#[test]
fn a_turned_arc_blends_with_the_background_as_an_upright_one_does() {
    // Translucent, round and flat ends, over a Background with light and
    // dark: turning the finished picture is what the overlay must match.
    let background = RgbImage::from_fn(200, 200, |x, y| Rgb([x as u8, 255 - y as u8, 90]));
    for style in [
        r#""gapDegree":90,"borderBgColor":["255,0,0,0.6","0,255,0,0.3"]"#,
        r#""gapDegree":90,"borderBgType":"single","borderBgColor":["255,255,255,0.5"]"#,
        r#""borderBgType":"cut""#,
    ] {
        let items = [
            arc_item(style, ""),
            block_item(r#""rotate":30,"borderRadius":9,"backgroundColor":["255,255,0,0.5"]"#),
        ]
        .join(",");
        let upright = draw_on(&renderer(&items), &background, Some(60.0));
        assert!(upright != background, "something is drawn");
        for degrees in [0, 5] {
            let rotation = Rotation::from_degrees(degrees);
            let turned = draw_on(
                &renderer(&items).turned(rotation),
                &rotation.turn(background.clone()),
                Some(60.0),
            );
            let expected = rotation.turn(upright.clone());
            // The corners turn in from outside the picture; the panel is round.
            let worst = turned
                .enumerate_pixels()
                .filter(|(x, y, _)| (f64::from(*x) - 99.5).hypot(f64::from(*y) - 99.5) < 98.0)
                .flat_map(|(x, y, p)| {
                    let e = expected.get_pixel(x, y).0;
                    p.0.into_iter().zip(e).map(|(a, b)| a.abs_diff(b))
                })
                .max()
                .unwrap();
            assert!(worst <= 5, "{style} at {degrees}: off by {worst}");
        }
    }
}
