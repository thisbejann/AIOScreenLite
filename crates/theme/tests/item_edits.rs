//! Item edits beyond moving: `set`, `add`, `remove`, `duplicate`, `reorder`
//! and `set_background`. They work on documents in memory, opened from the
//! fixtures, and never save.

use std::path::PathBuf;

use aioscreen_theme::{
    Align, EditError, Library, MediaKind, NewItem, Placement, Property, Rgba, TextShadow,
    ThemeDocument, Toward, WidgetKind,
};
use serde_json::{json, Value};

fn open(name: &str) -> ThemeDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/library/themes")
        .join(name);
    ThemeDocument::open(path).unwrap()
}

fn watching_universe() -> ThemeDocument {
    open("46_2400_1080_WatchingUniverse_clock.json")
}

/// The paths of the leaves that differ between two documents; a key added
/// or removed shows as its object's path.
fn differences(a: &Value, b: &Value) -> Vec<String> {
    fn walk(path: String, a: &Value, b: &Value, out: &mut Vec<String>) {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) if x.keys().eq(y.keys()) => {
                for (key, value) in x {
                    walk(format!("{path}/{key}"), value, &y[key], out);
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    walk(format!("{path}/{i}"), p, q, out);
                }
            }
            _ if a == b => {}
            _ => out.push(path),
        }
    }
    let mut out = Vec::new();
    walk(String::new(), a, b, &mut out);
    out
}

fn ids(doc: &ThemeDocument) -> Vec<String> {
    doc.theme().widgets.iter().map(|w| w.id.clone()).collect()
}

const RED: Rgba = Rgba {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};

#[test]
fn each_property_changes_only_its_own_fields() {
    // st02 is a data Item (index 1), st01 a text Item (index 0).
    let style = |field: &str| format!("/children/1/children/{field}");
    let cases: Vec<(Property, Vec<String>)> = vec![
        (
            Property::Source("graphics_temperature".into()),
            vec![style("dataSource")],
        ),
        (
            Property::Format("HH:mm".into()),
            vec!["/children/1/children".into()],
        ),
        (Property::Decimals(2), vec![style("tofixCount")]),
        (Property::HideUnit(true), vec![style("hideUnit")]),
        (Property::Font("Arial".into()), vec![style("fontFamily")]),
        (Property::Size(30.0), vec![style("fontSize")]),
        (Property::Color(RED), vec![style("color")]),
        (Property::Bold(true), vec!["/children/1/children".into()]),
        (Property::Align(Align::Center), vec![style("align")]),
        (
            Property::Shadow(Some(TextShadow {
                offset_x: 2.0,
                offset_y: 3.0,
                color: RED,
            })),
            vec![
                style("textShadow/offsetX"),
                style("textShadow/offsetY"),
                style("textShadow/color"),
            ],
        ),
        (
            Property::Scale(2.0),
            vec!["/children/1/scale/0".into(), "/children/1/scale/1".into()],
        ),
    ];
    for (property, changed) in cases {
        let mut doc = watching_universe();
        let before = doc.json().clone();
        doc.set("st02", std::slice::from_ref(&property)).unwrap();
        assert_eq!(differences(&before, doc.json()), changed, "{property:?}");
        // A field added to the style is the only new key.
        let (old, new) = (&before["children"][1], &doc.json()["children"][1]);
        let added: Vec<&String> = new["children"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| old["children"].get(k.as_str()).is_none())
            .collect();
        assert!(added.len() <= 1, "{property:?} added {added:?}");
    }

    let mut doc = watching_universe();
    let before = doc.json().clone();
    doc.set("st01", &[Property::Text("Hi".into())]).unwrap();
    assert_eq!(
        differences(&before, doc.json()),
        ["/children/0/children/text"]
    );
}

#[test]
fn set_values_are_written_the_way_the_vendor_app_writes_them() {
    let mut doc = watching_universe();
    doc.set(
        "st02",
        &[
            Property::Font("Segoe UI".into()),
            Property::Color(Rgba { a: 128, ..RED }),
            Property::Bold(true),
            Property::Scale(1.5),
            Property::Decimals(1),
            Property::HideUnit(true),
            Property::Format("HH:mm".into()),
        ],
    )
    .unwrap();
    let entry = &doc.json()["children"][1];
    let style = &entry["children"];
    assert_eq!(style["fontFamily"], "\"Segoe UI\"");
    assert_eq!(style["color"], "255,0,0,0.502");
    assert_eq!(style["fontStyle"], json!(["bold"]));
    assert_eq!(style["tofixCount"], 1);
    assert_eq!(style["hideUnit"], true);
    assert_eq!(style["format"], "HH:mm");
    assert_eq!(entry["scale"], json!([1.5, 1.5]));

    let item = doc.item("st02").unwrap();
    assert_eq!(item.font_families, ["Segoe UI"]);
    assert!(item.bold && item.hide_unit);
    assert_eq!((item.scale, item.decimals), (1.5, 1));

    doc.set("st02", &[Property::Bold(false)]).unwrap();
    assert_eq!(
        doc.json()["children"][1]["children"]["fontStyle"],
        json!([])
    );
    assert!(!doc.item("st02").unwrap().bold);
}

#[test]
fn bold_keeps_the_other_font_styles() {
    // st01 has `fontStyle: ["600"]`.
    let mut doc = watching_universe();
    doc.set("st01", &[Property::Bold(true)]).unwrap();
    assert_eq!(
        doc.json()["children"][0]["children"]["fontStyle"],
        json!(["600", "bold"])
    );
    doc.set("st01", &[Property::Bold(false)]).unwrap();
    assert_eq!(
        doc.json()["children"][0]["children"]["fontStyle"],
        json!(["600"])
    );
}

#[test]
fn a_shadow_keeps_its_blur_and_none_removes_it() {
    let shadow = Property::Shadow(Some(TextShadow {
        offset_x: 4.0,
        offset_y: 5.0,
        color: RED,
    }));
    let mut doc = watching_universe();
    doc.set("st01", std::slice::from_ref(&shadow)).unwrap();
    assert_eq!(
        doc.json()["children"][0]["children"]["textShadow"],
        json!({"offsetX": 4, "offsetY": 5, "blurRadius": 6, "color": "255,0,0,1"})
    );
    let drawn = doc.item("st01").unwrap().shadow.unwrap();
    assert_eq!(
        (drawn.offset_x, drawn.offset_y, drawn.color),
        (4.0, 5.0, RED)
    );

    doc.set("st01", &[Property::Shadow(None)]).unwrap();
    assert!(doc.json()["children"][0]["children"]
        .get("textShadow")
        .is_none());
    assert!(doc.item("st01").unwrap().shadow.is_none());

    // A new shadow has no blur, as the player draws it.
    doc.set("st01", &[shadow]).unwrap();
    assert_eq!(
        doc.json()["children"][0]["children"]["textShadow"]["blurRadius"],
        0
    );
}

#[test]
fn a_source_the_player_does_not_read_is_refused() {
    let mut doc = watching_universe();
    let before = doc.json().clone();
    let err = doc
        .set("st02", &[Property::Source("cpuLayout_fanSpeed".into())])
        .unwrap_err();
    assert!(matches!(err, EditError::UnknownSource(s) if s == "cpuLayout_fanSpeed"));
    assert_eq!(doc.json(), &before);
    assert!(!doc.undo(), "a refused set is not an edit");
}

#[test]
fn an_existing_unknown_source_survives_other_edits() {
    // st05 shows cpuLayout_fanSpeed here, which the player does not read.
    let text = watching_universe()
        .to_json_string()
        .replace("cpuLayout_powerDraw", "cpuLayout_fanSpeed");
    let path = std::env::temp_dir().join(format!("aioscreen-unknown-{}.json", std::process::id()));
    std::fs::write(&path, text).unwrap();
    let opened = ThemeDocument::open(&path);
    std::fs::remove_file(&path).unwrap();
    let mut doc = opened.unwrap();
    doc.set("st05", &[Property::Size(50.0), Property::Color(RED)])
        .unwrap();
    assert_eq!(
        doc.json()["children"][4]["children"]["dataSource"],
        "cpuLayout_fanSpeed"
    );
    assert_eq!(
        doc.item("st05").unwrap().source.as_deref(),
        Some("cpuLayout_fanSpeed")
    );
}

#[test]
fn a_refused_property_leaves_the_others_unapplied() {
    let mut doc = watching_universe();
    let before = doc.json().clone();
    let err = doc
        .set("st02", &[Property::Size(30.0), Property::Decimals(4)])
        .unwrap_err();
    assert!(matches!(err, EditError::BadValue(_)), "{err}");
    assert_eq!(doc.json(), &before);
    for bad in [
        Property::Size(0.0),
        Property::Scale(f64::NAN),
        Property::Font(" ".into()),
        Property::Font("A\"B".into()),
        Property::Font("A, B".into()),
    ] {
        assert!(doc.set("st02", &[bad]).is_err());
    }
}

#[test]
fn a_property_of_another_item_type_is_refused() {
    let mut doc = watching_universe();
    let refused = [
        ("st01", Property::Source("time_current".into())), // text
        ("st02", Property::Text("x".into())),              // data
        ("st01", Property::Decimals(1)),                   // text
        ("st15", Property::Font("Arial".into())),          // progress
    ];
    for (item, property) in refused {
        let err = doc.set(item, &[property]).unwrap_err();
        assert!(matches!(err, EditError::NotApplicable { .. }), "{err}");
    }
    // A bar takes a source and a scale.
    doc.set(
        "st15",
        &[
            Property::Source("graphics_utilization".into()),
            Property::Scale(2.0),
        ],
    )
    .unwrap();
    let groups = open("23_480_340_small_theme_groups.json");
    let mut groups = groups;
    let err = groups.set("tnUh", &[Property::Scale(2.0)]).unwrap_err();
    assert!(matches!(err, EditError::NotApplicable { .. }), "{err}");
}

#[test]
fn set_is_one_undo_step() {
    let mut doc = watching_universe();
    let before = doc.json().clone();
    doc.set("st02", &[Property::Size(30.0), Property::Color(RED)])
        .unwrap();
    assert!(doc.undo());
    assert_eq!(doc.json(), &before);
}

#[test]
fn an_added_reading_is_listed_drawn_and_shaped_like_a_vendor_item() {
    let mut doc = watching_universe();
    let count = doc.theme().widgets.len();
    let id = doc
        .add(
            NewItem::Reading("graphics_temperature".into()),
            100.0,
            200.0,
        )
        .unwrap();

    let (millis, letters) = id.split_once('_').unwrap();
    assert!(!millis.is_empty() && millis.chars().all(|c| c.is_ascii_digit()));
    assert!(letters.len() == 4 && letters.chars().all(|c| c.is_ascii_alphabetic()));

    assert_eq!(doc.theme().widgets.len(), count + 1);
    let item = doc.theme().widgets.last().unwrap();
    assert_eq!(item.id, id, "added on top");
    assert_eq!(item.kind, WidgetKind::Data);
    assert_eq!(item.source.as_deref(), Some("graphics_temperature"));
    assert_eq!((item.x, item.y, item.scale), (100.0, 200.0, 1.0));

    // The Vendor App's field set for a new `data` Item.
    let entry = doc.json()["children"].as_array().unwrap().last().unwrap();
    let keys: Vec<&str> = entry
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["id", "_chosed", "_checked", "icon", "label", "type", "children", "tx", "ty", "scale"]
    );
    let style: Vec<&str> = entry["children"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        style,
        [
            "dataSource",
            "keepRatio",
            "x",
            "y",
            "rotate",
            "align",
            "fontFamily",
            "fontSize",
            "color",
            "tofixCount"
        ]
    );
}

#[test]
fn an_added_text_is_a_fixed_label() {
    let mut doc = watching_universe();
    let id = doc.add(NewItem::Text("Hello".into()), 5.0, 6.0).unwrap();
    let item = doc.item(&id).unwrap();
    assert_eq!(item.kind, WidgetKind::Text);
    assert_eq!(item.text, "Hello");
    let entry = doc.json()["children"].as_array().unwrap().last().unwrap();
    assert_eq!(entry["type"], "text");
    assert_eq!(entry["icon"], "text");
    // The Vendor App's editor stores a hidden source on text Items too.
    assert!(entry["children"]["dataSource"].is_string());
}

#[test]
fn adding_a_source_the_player_does_not_read_is_refused() {
    let mut doc = watching_universe();
    let err = doc
        .add(NewItem::Reading("graphics_fanSpeed".into()), 0.0, 0.0)
        .unwrap_err();
    assert!(matches!(err, EditError::UnknownSource(_)));
    assert!(doc.add(NewItem::Text("x".into()), f64::NAN, 0.0).is_err());
    assert!(!doc.undo());
}

#[test]
fn remove_deletes_exactly_one_item() {
    let mut doc = watching_universe();
    let before = ids(&doc);
    assert_eq!(doc.remove("st02").unwrap(), "1796861900002_st02");
    let after = ids(&doc);
    assert_eq!(after.len(), before.len() - 1);
    let expected: Vec<String> = before
        .into_iter()
        .filter(|id| id != "1796861900002_st02")
        .collect();
    assert_eq!(after, expected);
    assert!(doc.undo());
    assert!(doc.item("st02").is_ok());
}

#[test]
fn a_group_with_items_is_not_removed_but_its_items_are() {
    let mut doc = open("23_480_340_small_theme_groups.json");
    let group = "1749213387000_tnUh";
    let err = doc.remove("tnUh").unwrap_err();
    assert!(matches!(err, EditError::GroupNotEmpty(id) if id == group));
    let members: Vec<String> = doc.json()["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["parentId"] == group)
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(!members.is_empty());
    for member in &members {
        doc.remove(member).unwrap();
    }
    assert_eq!(doc.remove("tnUh").unwrap(), group);
}

#[test]
fn duplicate_copies_an_item_with_a_new_id_just_above_it() {
    let mut doc = watching_universe();
    let original = doc.json()["children"][1].clone();
    let copy_id = doc.duplicate("st02").unwrap();
    assert_ne!(copy_id, "1796861900002_st02");

    let items = doc.json()["children"].as_array().unwrap();
    assert_eq!(items[2]["id"], copy_id.as_str());
    let mut copy = items[2].clone();
    assert_eq!(copy["children"]["x"], 87);
    assert_eq!(copy["children"]["y"], 872);
    copy["id"] = original["id"].clone();
    copy["children"]["x"] = original["children"]["x"].clone();
    copy["children"]["y"] = original["children"]["y"].clone();
    assert_eq!(copy, original, "the rest is the same");

    let groups = open("23_480_340_small_theme_groups.json");
    let mut groups = groups;
    assert!(matches!(
        groups.duplicate("tnUh"),
        Err(EditError::IsGroup(_))
    ));
}

#[test]
fn reorder_swaps_with_the_neighbour_and_stops_at_the_ends() {
    let mut doc = watching_universe();
    let start = ids(&doc);
    assert!(doc.reorder("st02", Toward::Front).unwrap());
    let mut expected = start.clone();
    expected.swap(1, 2);
    assert_eq!(ids(&doc), expected);
    assert!(doc.reorder("st02", Toward::Back).unwrap());
    assert_eq!(ids(&doc), start);

    assert!(
        !doc.reorder("st01", Toward::Back).unwrap(),
        "already backmost"
    );
    assert!(
        !doc.reorder("st22", Toward::Front).unwrap(),
        "already frontmost"
    );
    assert!(doc.undo() && doc.undo());
    assert!(!doc.undo(), "only the two real reorders were edits");
}

#[test]
fn set_background_writes_a_picture_or_a_video_and_keeps_other_keys() {
    let mut doc = watching_universe();
    let placement = Placement {
        x: 10.0,
        y: 5.0,
        width: 80.0,
        height: 75.5,
    };
    let was = doc.json().clone();
    doc.set_background(Some("media/image/new.jpg"), placement)
        .unwrap();
    let json = doc.json();
    assert_eq!(json["bgConfig"]["src"], "media/image/new.jpg");
    assert_eq!(json["bgConfig"]["unit"], "%");
    assert_eq!(json["bgConfig"]["x"], 10);
    assert_eq!(json["bgConfig"]["height"], 75.5);
    assert_eq!(json["bgConfig"]["aspect"], 2400.0 / 1080.0);
    assert_eq!(json["bgMedia"], json!(["media/image/new.jpg"]));
    for path in differences(&was, json) {
        assert!(
            path.starts_with("/bgConfig") || path.starts_with("/bgMedia"),
            "{path}"
        );
    }
    assert_eq!(doc.theme().background.placement, placement);

    doc.set_background(Some("media/video/clip.mp4"), placement)
        .unwrap();
    assert_eq!(doc.json()["bgConfig"]["src"], "media/video/clip.mp4");
    let background = &doc.theme().background;
    assert_eq!(background.media.as_ref().unwrap().kind, MediaKind::Video);
    assert_eq!(background.placement, placement);
    assert!(doc.undo() && doc.undo());
    assert_eq!(doc.json(), &was, "each was one step");

    doc.set_background(None, Placement::FILL).unwrap();
    assert!(doc.theme().background.media.is_none());

    let before = doc.json().clone();
    let bad = Placement {
        x: f64::INFINITY,
        ..Placement::FILL
    };
    assert!(doc.set_background(Some("a.jpg"), bad).is_err());
    assert!(doc.set_placement(bad).is_err());
    assert_eq!(doc.json(), &before);
}

#[test]
fn set_placement_moves_only_the_window() {
    let mut doc = watching_universe();
    let before = doc.json().clone();
    let at = Placement {
        x: 1.0,
        y: 2.0,
        width: 90.0,
        height: 80.0,
    };
    doc.set_placement(at).unwrap();
    assert_eq!(doc.theme().background.placement, at);
    for path in differences(&before, doc.json()) {
        assert!(path.starts_with("/bgConfig"), "{path}");
    }
    assert!(doc.undo());
    assert_eq!(doc.json(), &before);

    // A video Theme that names its file in `bgMedia` alone gets it in
    // `bgConfig` too.
    let mut video = open("30_2400_1080_Space_video.json");
    let file = video.theme().background.media.clone().unwrap();
    video.set_placement(at).unwrap();
    assert_eq!(video.json()["bgConfig"]["src"], file.path.as_str());
    assert_eq!(video.theme().background.media, Some(file));
    assert_eq!(video.theme().background.placement, at);
}

#[test]
fn the_covering_window_has_the_canvas_shape_and_zooms_about_its_centre() {
    let canvas = (2400, 1080);
    // Wider than the canvas: all the height, less of the width.
    let wide = Placement::covering((4800, 1080), canvas);
    assert_eq!((wide.width, wide.height), (50.0, 100.0));
    assert_eq!((wide.x, wide.y), (25.0, 0.0));
    // Narrower: all the width, centred down.
    let tall = Placement::covering((1600, 1200), canvas);
    assert_eq!((tall.width, tall.height), (100.0, 60.0));
    assert_eq!((tall.x, tall.y), (0.0, 20.0));
    assert_eq!(tall.zoom(), 1.0);

    let twice = tall.zoomed(2.0);
    assert_eq!((twice.width, twice.height), (50.0, 30.0));
    assert_eq!((twice.x, twice.y), (25.0, 35.0));
    assert_eq!(twice.zoom(), 2.0);
    assert_eq!(twice.zoomed(1.0), tall);
    // A window of the canvas's shape goes to 400%; one of another stops
    // where its area reaches a sixteenth of the picture.
    assert_eq!(Placement::FILL.zoomed(9.0).zoom(), 4.0);
    assert!((tall.zoomed(9.0).zoom() - (6000.0_f64 / 625.0).sqrt()).abs() < 1e-9);

    // Held: a window outside the picture is brought back in, and none is
    // smaller than a sixteenth of it.
    let wild = Placement {
        x: 400.0,
        y: -400.0,
        width: 400.0,
        height: 1.0,
    }
    .held();
    assert_eq!(
        (wild.x, wild.y, wild.width, wild.height),
        (0.0, 0.0, 100.0, 6.25)
    );
    let pano = Placement::covering((20000, 1000), canvas);
    assert!((pano.width - 100.0 / 9.0).abs() < 1e-9 && pano.height == 100.0);
}

#[test]
fn zooming_keeps_the_windows_shape_so_it_can_zoom_back() {
    let canvas = (2400, 1080);
    // 16:9, 9:16 and a panorama: zooming all the way in and out again.
    for media in [(1920, 1080), (1080, 1920), (20000, 1000)] {
        let window = Placement::covering(media, canvas);
        let shape = window.width / window.height;
        let close = window.zoomed(4.0);
        assert!(
            (close.width / close.height - shape).abs() < 1e-9,
            "{media:?}"
        );
        assert!(close.zoom() > 1.0, "{media:?}: {close:?}");
        assert_eq!(close.held(), close, "what is written is what is drawn");
        let back = close.zoomed(1.0);
        assert!((back.width - window.width).abs() < 1e-9, "{media:?}");
        assert!((back.height - window.height).abs() < 1e-9, "{media:?}");
    }
}

#[test]
fn import_media_copies_into_the_folder_of_its_kind_under_a_new_name() {
    let dir = std::env::temp_dir().join(format!("aioscreen-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let library = Library::new(dir.join("library"));
    let picture = dir.join("My Photo.PNG");
    std::fs::write(&picture, b"picture").unwrap();
    let clip = dir.join(format!("{}.mp4", "a".repeat(120)));
    std::fs::write(&clip, b"clip").unwrap();

    let first = library.import_media(&picture).unwrap();
    let second = library.import_media(&picture).unwrap();
    assert_ne!(first, second);
    assert!(first.starts_with("media/image/My Photo_") && first.ends_with(".png"));
    assert_eq!(
        std::fs::read(library.media_path(&first)).unwrap(),
        b"picture"
    );
    assert_eq!(std::fs::read(&picture).unwrap(), b"picture");
    let video = library.import_media(&clip).unwrap();
    assert!(video.starts_with("media/video/aaa") && video.ends_with(".mp4"));
    assert!(video.len() < 100, "{video}");

    let text = dir.join("notes.txt");
    std::fs::write(&text, b"x").unwrap();
    assert!(library.import_media(&text).is_err());
    assert!(library.import_media(&dir.join("gone.jpg")).is_err());
    let leftovers = std::fs::read_dir(dir.join("library/media/image"))
        .unwrap()
        .count();
    assert_eq!(leftovers, 2, "no temporary files");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_alpha_reads_back_as_it_was_set() {
    let mut doc = watching_universe();
    for a in 0..=255u8 {
        let color = Rgba { a, ..RED };
        doc.set("st02", &[Property::Color(color)]).unwrap();
        assert_eq!(doc.item("st02").unwrap().color, color);
    }
}

#[test]
fn a_theme_with_no_items_list_gets_one_when_an_item_is_added() {
    // "Space" has no `children` at all.
    let space = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../player/tests/fixtures/library/themes/41_2400_1080_Space.json");
    let mut doc = ThemeDocument::open(space).unwrap();
    assert!(doc.json().get("children").is_none());

    let id = doc.add(NewItem::Text("Hi".into()), 5.0, 6.0).unwrap();
    assert_eq!(ids(&doc), [id]);
    assert!(doc.undo());
    assert!(doc.json().get("children").is_none());
}

#[test]
fn an_edit_that_changes_nothing_is_not_an_undo_step() {
    let mut doc = watching_universe();
    doc.set("st02", &[Property::Size(30.0)]).unwrap();
    assert!(doc.undo());
    let before = doc.json().clone();

    // The value the file already holds.
    let held = doc.item("st02").unwrap().clone();
    doc.set("st02", &[Property::Source(held.source.unwrap())])
        .unwrap();
    doc.move_item("st02", held.x, held.y).unwrap();
    assert_eq!(doc.json(), &before);
    assert!(!doc.can_undo());
    assert!(doc.can_redo(), "redo is not lost");
}
