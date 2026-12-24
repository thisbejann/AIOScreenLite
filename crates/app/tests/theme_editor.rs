//! The Theme Editor's logic through the seams its window uses: the session
//! (selection, drag, undo, save, the file changing under it) and the canvas
//! (the player's renderer drawing the document). A scratch copy of the
//! fixture library stands in for the Vendor App's folder; no window opens.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_lcd::protocol::{encode_command, Command};
use aioscreen_lcd::{DeviceInfo, Lcd};
use aioscreen_player::{
    load_scene, Bounds, Clock, FontBook, Renderer, Rotation, SharedReadings, SystemClock,
    VideoOptions,
};
use aioscreen_theme::{Align, Library, NewItem, Property, Rgba, TextShadow, ThemeDocument, Widget};
use aioscreenlite::canvas::{Canvas, CanvasEnv};
use aioscreenlite::editor::{
    import_background, item_boxes, source_label, time_formats, Content, DiskChange, Edit, ItemBox,
    SaveError, Session,
};

mod common;
use common::Scratch;

const UNIVERSE: &str = "46_2400_1080_WatchingUniverse.json";
const ST01: &str = "1796861900001_st01";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library")
}

/// A scratch copy of the fixture library, with the Theme's GIF swapped for a
/// JPEG so no ffmpeg is needed.
fn library(name: &str) -> (Scratch, Library) {
    let dir = Scratch::new(&format!("aioscreenlite-editor-{name}"));
    copy_dir(&fixtures(), &dir);
    let theme = dir.join("themes").join(UNIVERSE);
    let text = std::fs::read_to_string(&theme).unwrap().replace(
        "ht_3818ce9b1b9402e219e3fbeb7b5c562a.gif",
        "ht_853f8598cc171e48a3b658696a67815d.jpg",
    );
    std::fs::write(&theme, text).unwrap();
    let library = Library::new(dir.to_path_buf());
    (dir, library)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn universe(dir: &Path) -> PathBuf {
    dir.join("themes").join(UNIVERSE)
}

fn position(session: &Session, id: &str) -> (f64, f64) {
    let w = session
        .theme()
        .widgets
        .iter()
        .find(|w| w.id.ends_with(id))
        .unwrap();
    (w.x, w.y)
}

/// `CPU` is drawn at (67, 802).
fn boxes() -> Vec<ItemBox> {
    vec![ItemBox {
        id: ST01.into(),
        label: "Text \"CPU\" (st01)".into(),
        bounds: Bounds {
            left: 67.0,
            top: 802.0,
            width: 100.0,
            height: 50.0,
        },
        placeholder: false,
    }]
}

fn device() -> DeviceInfo {
    let json = r#"{"data":{"uid":"TEST","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0"}}"#;
    let reply = encode_command(Command::GetDeviceInfo, json.as_bytes());
    Lcd::connect(FakeTransport::replying([reply]))
        .unwrap()
        .info()
        .clone()
}

#[test]
fn dragging_an_item_moves_it_and_undoes_as_one_step() {
    let (dir, _) = library("drag");
    let mut session = Session::open(universe(&dir)).unwrap();
    assert!(!session.dirty());

    session.press(&boxes(), (80.0, 810.0), false, 0.0);
    assert_eq!(session.selected(), Some(ST01));
    for step in 1..=5 {
        let at = f64::from(step) * 10.0;
        assert!(session.drag_to(80.0 + at, 810.0 + at / 2.0, 0.0));
    }
    session.release();

    assert_eq!(position(&session, "st01"), (117.0, 827.0));
    assert!(session.dirty());
    assert!(session.undo());
    assert_eq!(position(&session, "st01"), (67.0, 802.0));
    assert!(!session.dirty());
    assert!(!session.can_undo(), "the drag was one undo step");
    assert!(session.redo());
    assert_eq!(position(&session, "st01"), (117.0, 827.0));
}

#[test]
fn a_click_on_nothing_selects_nothing() {
    let (dir, _) = library("click");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.press(&boxes(), (1000.0, 100.0), false, 0.0);
    session.release();
    assert_eq!(session.selected(), None);
    assert!(!session.dirty());
}

#[test]
fn arrow_keys_nudge_one_pixel_and_shift_ten() {
    let (dir, _) = library("nudge");
    let mut session = Session::open(universe(&dir)).unwrap();
    assert!(!session.nudge(1, 0), "nothing is selected");
    session.select(Some(ST01.into()));
    assert!(session.nudge(1, 0));
    assert!(session.nudge(0, 10));
    assert_eq!(position(&session, "st01"), (68.0, 812.0));
    session.undo();
    assert_eq!(position(&session, "st01"), (68.0, 802.0));
}

#[test]
fn the_first_save_makes_an_edited_copy_with_a_picture_and_later_saves_replace_it() {
    let (dir, library) = library("save");
    let original = std::fs::read(universe(&dir)).unwrap();
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.nudge(5, 0);

    let jpeg = b"\xff\xd8not really a picture";
    let first = session.save(library.root(), Some(jpeg)).unwrap();
    assert!(first.copied);
    assert_eq!(first.label, "WatchingUniverse (edited)");
    assert_eq!(std::fs::read(universe(&dir)).unwrap(), original);
    assert!(!session.dirty());
    assert_eq!(session.path(), first.path);
    let picture = session.theme().preview.clone().unwrap();
    assert_eq!(std::fs::read(library.media_path(&picture)).unwrap(), jpeg);
    assert!(picture.contains(&session.theme().id));

    session.nudge(5, 0);
    let second = session.save(library.root(), Some(jpeg)).unwrap();
    assert!(!second.copied);
    assert_eq!(second.path, first.path);
    let reopened = Session::open(&second.path).unwrap();
    assert_eq!(position(&reopened, "st01"), (77.0, 802.0));
}

#[test]
fn our_own_save_is_not_a_change_on_disk_but_an_outside_one_is() {
    let (dir, library) = library("disk");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.nudge(1, 0);
    session.save(library.root(), Some(b"x")).unwrap();
    assert_eq!(session.disk_changed(), DiskChange::None, "our own save");

    // `aioscreen theme move`, from outside.
    let mut other = ThemeDocument::open(session.path()).unwrap();
    other.move_item("st01", 300.0, 400.0).unwrap();
    other.save().unwrap();
    assert_eq!(session.disk_changed(), DiskChange::Reloaded);
    assert_eq!(position(&session, "st01"), (300.0, 400.0));
    assert!(!session.dirty());
}

#[test]
fn an_outside_change_with_unsaved_edits_waits_for_an_answer() {
    let (dir, library) = library("conflict");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.nudge(1, 0);
    session.save(library.root(), Some(b"x")).unwrap();
    session.nudge(0, 1);
    assert!(session.dirty());

    let mut other = ThemeDocument::open(session.path()).unwrap();
    other.move_item("st01", 300.0, 400.0).unwrap();
    other.save().unwrap();
    assert_eq!(session.disk_changed(), DiskChange::Conflict);
    assert!(session.conflict());
    assert_eq!(position(&session, "st01"), (68.0, 803.0), "mine stays");

    session.keep_mine();
    assert!(!session.conflict());
    assert_eq!(session.disk_changed(), DiskChange::None, "asked once");
    assert!(session.dirty());
    // Undoing every edit of mine is not "saved": the file holds theirs.
    while session.undo() {}
    assert!(session.dirty(), "mine can still be saved over theirs");
    session.redo();

    // The other answer: take the file's.
    other.move_item("st01", 10.0, 20.0).unwrap();
    other.save().unwrap();
    assert_eq!(session.disk_changed(), DiskChange::Conflict);
    session.reload().unwrap();
    assert_eq!(position(&session, "st01"), (10.0, 20.0));
    assert!(!session.dirty() && !session.conflict());
}

#[test]
fn a_save_never_writes_over_a_change_it_has_not_shown() {
    let (dir, library) = library("unseen");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.nudge(1, 0);
    session.save(library.root(), None).unwrap();
    session.nudge(1, 0);

    // Changed behind the editor's back, before any watcher said so.
    let mut other = ThemeDocument::open(session.path()).unwrap();
    other.move_item("st01", 300.0, 400.0).unwrap();
    other.save().unwrap();
    let theirs = std::fs::read(session.path()).unwrap();

    let refused = session.save(library.root(), None);
    assert!(
        matches!(refused, Err(SaveError::ChangedOnDisk)),
        "{refused:?}"
    );
    assert!(session.conflict(), "the bar asks");
    assert_eq!(std::fs::read(session.path()).unwrap(), theirs);

    session.keep_mine();
    session.save(library.root(), None).unwrap();
    assert_ne!(std::fs::read(session.path()).unwrap(), theirs);
}

#[test]
fn a_placeholders_box_is_scaled_and_a_group_has_none() {
    let (dir, _) = library("placeholders");
    let path = universe(&dir);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["children"] = serde_json::json!([
        {"id": "1_pic1", "type": "picture", "scale": [2, 3],
         "children": {"x": 100, "y": 200, "width": 40, "height": 40}},
        {"id": "1_grp1", "type": "group", "children": {}},
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let session = Session::open(&path).unwrap();
    let boxes = item_boxes(session.theme(), &[]);
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    let b = boxes[0].bounds;
    assert_eq!(
        (b.left, b.top, b.width, b.height),
        (80.0, 160.0, 80.0, 120.0)
    );
}

#[test]
fn cancel_goes_back_to_the_last_save() {
    let (dir, library) = library("cancel");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.select(Some(ST01.into()));
    session.nudge(10, 0);
    session.reload().unwrap();
    assert_eq!(position(&session, "st01"), (67.0, 802.0));
    assert!(!session.dirty());

    session.nudge(10, 0);
    session.save(library.root(), Some(b"x")).unwrap();
    session.nudge(10, 0);
    session.reload().unwrap();
    assert_eq!(position(&session, "st01"), (77.0, 802.0));
}

#[test]
fn the_canvas_is_the_players_render_of_the_document() {
    let (dir, library) = library("canvas");
    let mut doc = ThemeDocument::open(universe(&dir)).unwrap();
    // The clock moves between two renders.
    doc.remove("st21").unwrap();
    doc.remove("st22").unwrap();
    let theme = doc.theme().clone();

    let device = device();
    // The player's readings, as the canvas is handed them.
    let readings = SharedReadings::new();
    readings.set("cpuLayout_temperature", 55.0);
    readings.set("graphics_utilization", 12.0);
    let env = CanvasEnv {
        library: library.clone(),
        readings: readings.clone(),
        device: device.clone(),
        screen: None,
        video: VideoOptions {
            rotation: Rotation::NONE,
            ffmpeg: None,
            cache_root: dir.join("cache"),
            cache_limit_bytes: 1 << 30,
            fps: 30,
        },
    };
    let (tx, rx) = mpsc::channel();
    let canvas = Canvas::start(env, move |frame| {
        let _ = tx.send(frame);
    });
    canvas.draw(theme.clone(), 0);
    let frame = rx.recv_timeout(Duration::from_secs(20)).unwrap();

    let size = device.canvas_size();
    let backdrop = load_scene(&theme, &library, size).unwrap();
    let renderer = Renderer::new(&theme, size.0, &mut FontBook::system());
    let samples = renderer.samples(&SystemClock::new().local_time(), &mut readings.clone());
    let expected = renderer.draw(&backdrop.0, &samples);
    assert_eq!(frame.pixels.as_bytes(), expected.as_raw().as_slice());

    // The boxes are in the Theme's pixels: "CPU" is drawn at (67, 802).
    let cpu = frame.boxes.iter().find(|b| b.id == ST01).unwrap();
    assert!((cpu.bounds.left - 67.0).abs() < 1.0 && (cpu.bounds.top - 802.0).abs() < 1.0);
    assert!(cpu.bounds.width > 20.0 && cpu.bounds.height > 20.0);
    assert!(frame.boxes.iter().any(|b| b.id.ends_with("st02")));

    // The card's picture is the same frame, as a JPEG.
    let picture = canvas.picture(theme, 0).unwrap();
    assert_eq!(&picture[..2], b"\xff\xd8");
}

/// The full id of the Item whose id ends in `short`, selected.
fn select(session: &mut Session, short: &str) -> String {
    let id = widget(session, short).id.clone();
    session.select(Some(id.clone()));
    id
}

fn widget<'a>(session: &'a Session, short: &str) -> &'a Widget {
    session
        .theme()
        .widgets
        .iter()
        .find(|w| w.id.ends_with(short))
        .unwrap()
}

#[test]
fn the_inspector_shows_what_applies_to_each_type_of_item() {
    let (dir, _) = library("inspector");
    let mut session = Session::open(universe(&dir)).unwrap();
    assert_eq!(session.inspector(), None, "nothing is selected");

    select(&mut session, "st01");
    let text = session.inspector().unwrap();
    assert_eq!(text.content, Content::Text("CPU".into()));
    assert_eq!((text.x, text.y, text.scale), (67.0, 802.0, 1.0));
    assert_eq!(text.style.unwrap().font, "Cascadia Mono");

    select(&mut session, "st02");
    assert_eq!(
        session.inspector().unwrap().content,
        Content::Reading {
            source: "cpuLayout_temperature".into(),
            format: None,
            number: Some((0, false)),
        }
    );

    select(&mut session, "st21");
    assert_eq!(
        session.inspector().unwrap().content,
        Content::Reading {
            source: "time_current".into(),
            format: Some("h:mm".into()),
            number: None,
        }
    );

    select(&mut session, "st15");
    let bar = session.inspector().unwrap();
    assert_eq!(
        bar.content,
        Content::Bar {
            source: "memLayout_utilization".into()
        }
    );
    assert_eq!(bar.style, None);
}

#[test]
fn a_placeholder_has_position_and_scale_and_a_group_has_no_inspector() {
    let (dir, _) = library("inspector-other");
    let path = universe(&dir);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["children"] = serde_json::json!([
        {"id": "1_pic1", "type": "picture", "scale": [2, 2],
         "children": {"x": 100, "y": 200, "width": 40, "height": 40}},
        {"id": "1_grp1", "type": "group", "children": {}},
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut session = Session::open(&path).unwrap();

    select(&mut session, "pic1");
    let picture = session.inspector().unwrap();
    assert_eq!((picture.content, picture.style), (Content::None, None));
    assert_eq!((picture.x, picture.y, picture.scale), (100.0, 200.0, 2.0));

    select(&mut session, "grp1");
    assert_eq!(session.inspector(), None);
}

#[test]
fn inspector_edits_write_their_fields() {
    let (dir, _) = library("inspector-edits");
    let mut session = Session::open(universe(&dir)).unwrap();
    select(&mut session, "st02");
    let red = Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    // The fixture's text has a shadow. A new one is 2, 2, half black.
    assert!(session.edit(Edit::Shadow(false)));
    assert_eq!(widget(&session, "st02").shadow, None);
    assert!(!session.edit(Edit::ShadowX(1.0)), "there is no shadow");
    assert!(session.edit(Edit::Shadow(true)));
    let shadow = widget(&session, "st02").shadow.unwrap();
    assert_eq!(
        (shadow.offset_x, shadow.offset_y, shadow.color.a),
        (2.0, 2.0, 128)
    );
    for edit in [
        Edit::X(100.0),
        Edit::Y(200.0),
        Edit::Set(Property::Scale(1.5)),
        Edit::Set(Property::Source("graphics_temperature".into())),
        Edit::Set(Property::Decimals(2)),
        Edit::Set(Property::HideUnit(true)),
        Edit::Set(Property::Font("Source Code Pro".into())),
        Edit::Set(Property::Size(40.0)),
        Edit::Set(Property::Color(red)),
        Edit::Set(Property::Bold(true)),
        Edit::Set(Property::Align(Align::Right)),
        Edit::ShadowX(5.0),
        Edit::ShadowY(-3.0),
        Edit::ShadowColor(red),
    ] {
        assert!(session.edit(edit.clone()), "{edit:?}");
    }
    let w = widget(&session, "st02");
    assert_eq!((w.x, w.y, w.scale), (100.0, 200.0, 1.5));
    assert_eq!(w.source.as_deref(), Some("graphics_temperature"));
    assert_eq!((w.decimals, w.hide_unit), (2, true));
    assert_eq!(w.font_families, ["Source Code Pro"]);
    assert_eq!((w.font_size, w.color, w.bold), (40.0, red, true));
    assert_eq!(w.align, Align::Right);
    assert_eq!(
        w.shadow,
        Some(TextShadow {
            offset_x: 5.0,
            offset_y: -3.0,
            color: red
        })
    );

    // A value the file cannot take changes nothing.
    assert!(!session.edit(Edit::Set(Property::Size(0.0))));
    assert!(!session.edit(Edit::X(f64::NAN)));

    select(&mut session, "st01");
    assert!(session.edit(Edit::Set(Property::Text("Processor".into()))));
    assert_eq!(widget(&session, "st01").text, "Processor");
}

#[test]
fn edits_of_one_field_in_a_row_undo_as_one_step() {
    let (dir, _) = library("coalesce");
    let mut session = Session::open(universe(&dir)).unwrap();
    select(&mut session, "st01");
    let text = |session: &Session| widget(session, "st01").text.clone();
    let type_in =
        |session: &mut Session, typed: &str| session.edit(Edit::Set(Property::Text(typed.into())));

    for typed in ["G", "GP", "GPU"] {
        assert!(type_in(&mut session, typed));
    }
    // Enter ends the step; the next typing is another.
    session.commit();
    assert!(type_in(&mut session, "GPU 1"));
    // So does another field.
    assert!(session.edit(Edit::X(10.0)));
    assert!(type_in(&mut session, "GPU 12"));

    assert!(session.undo());
    assert_eq!(text(&session), "GPU 1");
    assert!(session.undo());
    assert_eq!(widget(&session, "st01").x, 67.0);
    assert!(session.undo());
    assert_eq!(text(&session), "GPU");
    assert!(session.undo());
    assert_eq!(text(&session), "CPU");
    assert!(!session.can_undo());

    // A drag that comes back to where it began leaves no step.
    select(&mut session, "st01");
    assert!(session.edit(Edit::X(80.0)));
    assert!(session.edit(Edit::X(67.0)));
    assert!(!session.can_undo());
    assert!(!session.dirty());
}

#[test]
fn a_rename_is_unsaved_until_save_and_moves_the_file() {
    let (dir, library) = library("rename");
    let mut session = Session::open(universe(&dir)).unwrap();
    assert!(session.rename("Space").is_err(), "another Theme has it");
    assert!(!session.dirty());

    session.rename("Stars").unwrap();
    assert!(session.dirty() && session.can_undo());
    let saved = session.save(library.root(), None).unwrap();
    assert!(saved.copied, "a Vendor original is not renamed");
    assert!(universe(&dir).is_file());
    assert_eq!(saved.label, "Stars");

    session.rename("Night sky").unwrap();
    let renamed = session.save(library.root(), None).unwrap();
    assert!(!renamed.copied);
    assert!(!saved.path.exists(), "the file follows the name");
    assert_eq!(session.path(), renamed.path);
    assert_eq!(session.disk_changed(), DiskChange::None, "our own save");
    assert!(!session.dirty());
}

#[test]
fn an_unknown_source_is_named_and_kept() {
    let (dir, _) = library("unknown-source");
    let theme = std::fs::read_to_string(universe(&dir)).unwrap();
    let theme = theme.replace("cpuLayout_powerDraw", "cpuLayout_fanSpeed");
    std::fs::write(universe(&dir), theme).unwrap();
    let mut session = Session::open(universe(&dir)).unwrap();
    select(&mut session, "st05");
    let Content::Reading { source, number, .. } = session.inspector().unwrap().content else {
        panic!("st05 is a reading");
    };
    assert_eq!(source_label(&source), "(unknown: cpuLayout_fanSpeed)");
    assert_eq!(number, None);
    assert_eq!(source_label("cpuLayout_utilization"), "CPU load");

    assert!(session.edit(Edit::X(1.0)));
    assert_eq!(
        widget(&session, "st05").source.as_deref(),
        Some("cpuLayout_fanSpeed")
    );
}

#[test]
fn a_format_the_app_does_not_offer_stays_listed() {
    assert_eq!(time_formats("time_current", "h:mm")[0], "h:mm");
    assert_eq!(time_formats("time_current", "HH:mm").len(), 7);
    assert!(time_formats("time_current_12h", "h:mm A").contains(&"h:mm:ss A".into()));
}

#[test]
fn an_added_reading_and_text_are_selected_saved_and_drawn() {
    let (dir, library) = library("add");
    let mut session = Session::open(universe(&dir)).unwrap();
    assert!(session.add(NewItem::Reading("cpuLayout_temperature".into())));
    let reading = session.selected().unwrap().to_owned();
    assert!(session.add(NewItem::Text("Text".into())));
    let text = session.selected().unwrap().to_owned();
    assert_ne!(reading, text);

    let at = session.inspector().unwrap();
    assert_eq!(at.content, Content::Text("Text".into()));
    let (width, height) = (session.theme().width, session.theme().height);
    assert!((at.x - f64::from(width) / 2.0).abs() < 50.0);
    assert!((at.y - f64::from(height) / 2.0).abs() < 50.0);

    let saved = session.save(library.root(), None).unwrap();
    let reloaded = Session::open(&saved.path).unwrap();
    let theme = reloaded.theme();
    let renderer = Renderer::new(theme, theme.width, &mut FontBook::system());
    let samples = renderer.samples(&SystemClock::new().local_time(), &mut SharedReadings::new());
    let boxes = item_boxes(theme, &renderer.bounds(&samples));
    for id in [reading, text] {
        assert!(boxes.iter().any(|b| b.id == id && !b.placeholder), "{id}");
    }
}

#[test]
fn an_arc_and_a_block_are_drawn_and_are_no_placeholders() {
    let (dir, _) = library("shapes");
    let path = universe(&dir);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let style = serde_json::json!({
        "dataSource": "cpuLayout_temperature", "x": 100, "y": 200, "width": 300, "height": 300,
        "rotate": 0, "strokeWidth": 10, "gapDegree": 90, "trailColor": "0,255,0,1",
        "borderBgColor": ["255,0,0,1"],
    });
    json["children"] = serde_json::json!([
        {"id": "1_arc1", "type": "arc", "scale": [2, 1], "children": style},
        {"id": "1_blk1", "type": "block", "children": {"x": 900, "y": 200, "width": 200,
            "height": 60, "rotate": 90, "backgroundColor": ["255,0,0,1"]}},
        {"id": "1_pic1", "type": "picture", "children": {"x": 0, "y": 0}},
    ]);
    std::fs::write(&path, json.to_string()).unwrap();
    let mut session = Session::open(&path).unwrap();
    let theme = session.theme();
    let renderer = Renderer::new(theme, theme.width, &mut FontBook::new(vec![]));
    let samples = renderer.samples(&SystemClock::new().local_time(), &mut SharedReadings::new());
    let boxes = item_boxes(theme, &renderer.bounds(&samples));
    let shown = |id: &str| {
        let b = boxes.iter().find(|b| b.id == id).unwrap();
        let at = [b.bounds.left, b.bounds.top, b.bounds.width, b.bounds.height];
        (b.label.as_str(), b.placeholder, at.map(f64::round))
    };
    // The boxes are where the shapes are seen, scaled and turned.
    assert_eq!(
        shown("1_arc1"),
        (
            "Arc cpuLayout_temperature (arc1)",
            false,
            [-50.0, 200.0, 600.0, 300.0]
        )
    );
    assert_eq!(
        shown("1_blk1"),
        ("Block (blk1)", false, [970.0, 130.0, 60.0, 200.0])
    );
    assert!(shown("1_pic1").1, "a picture still is one");

    select(&mut session, "arc1");
    let arc = session.inspector().unwrap();
    assert_eq!((arc.content, arc.style), (Content::None, None));
}

#[test]
fn a_picked_font_changes_the_frame() {
    let (dir, library) = library("font-frame");
    let mut session = Session::open(universe(&dir)).unwrap();
    select(&mut session, "st01");
    let mut fonts = FontBook::new(vec![
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/fonts")
    ]);
    let mut frame = |session: &Session| {
        let theme = session.theme();
        let size = (theme.width, theme.height);
        let backdrop = load_scene(theme, &library, size).unwrap();
        let renderer = Renderer::new(theme, size.0, &mut fonts);
        let samples =
            renderer.samples(&SystemClock::new().local_time(), &mut SharedReadings::new());
        renderer.draw(&backdrop.0, &samples)
    };
    let before = frame(&session);
    assert!(session.edit(Edit::Set(Property::Font("Source Code Pro".into()))));
    let after = frame(&session);
    // "CPU" is drawn at (67, 802); the clock is elsewhere.
    let cpu = |f: &image::RgbImage| image::imageops::crop_imm(f, 67, 802, 100, 50).to_image();
    assert_ne!(cpu(&before), cpu(&after));
}

#[test]
fn a_fields_late_commit_does_not_end_the_drag_that_took_its_focus() {
    let (dir, _) = library("late-commit");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.press(&boxes(), (80.0, 810.0), false, 0.0);
    session.commit();
    assert!(session.drag_to(90.0, 810.0, 0.0));
    assert!(session.drag_to(100.0, 810.0, 0.0));
    session.release();
    assert!(session.undo());
    assert_eq!(position(&session, "st01"), (67.0, 802.0));
    assert!(!session.can_undo(), "the drag was one undo step");
}

#[test]
fn a_blank_theme_opens_draws_on_the_canvas_and_saves() {
    let (dir, library) = library("blank");
    let path = library.create_theme(2400, 1080).unwrap();
    let mut session = Session::open(&path).unwrap();
    assert_eq!(session.theme().label, "New Theme");
    assert!(session.layers().is_empty() && !session.dirty());

    let device = device();
    let env = CanvasEnv {
        library: library.clone(),
        readings: SharedReadings::new(),
        device: device.clone(),
        screen: None,
        video: VideoOptions {
            rotation: Rotation::NONE,
            ffmpeg: None,
            cache_root: dir.join("cache"),
            cache_limit_bytes: 1 << 30,
            fps: 30,
        },
    };
    let (tx, rx) = mpsc::channel();
    let canvas = Canvas::start(env, move |frame| {
        let _ = tx.send(frame);
    });
    canvas.draw(session.theme().clone(), 0);
    let frame = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(frame.boxes.is_empty());
    assert!(frame.pixels.as_bytes().iter().all(|&b| b == 0), "black");

    session.rename("Clock face").unwrap();
    let picture = canvas.picture(session.theme().clone(), 0).unwrap();
    let saved = session.save(library.root(), Some(&picture)).unwrap();
    assert!(!saved.copied, "a blank Theme saves in place");
    let listed = library.themes_for(2400, 1080).unwrap();
    assert!(listed
        .iter()
        .any(|t| t.label == "Clock face" && t.preview.is_some()));
}

#[test]
fn a_click_on_empty_canvas_selects_the_background_and_its_fields() {
    let (dir, _) = library("bg-select");
    let mut session = Session::open(universe(&dir)).unwrap();
    session.press(&boxes(), (1000.0, 100.0), false, 0.0);
    session.release();
    assert!(session.background_selected() && session.selected().is_none());
    let shown = session.inspector().unwrap();
    let Content::Background { file, zoom } = shown.content else {
        panic!("{:?}", shown.content);
    };
    assert_eq!(
        file.as_deref(),
        Some("ht_853f8598cc171e48a3b658696a67815d.jpg")
    );
    assert_eq!((shown.x, shown.y, zoom), (0.0, 0.0, 1.0));
    assert!(!session.dirty());

    session.press(&boxes(), (80.0, 810.0), false, 0.0);
    assert!(!session.background_selected(), "an Item takes its place");
    session.release();

    // A box dragged over empty canvas selects Items, not the Background.
    session.press(&boxes(), (1000.0, 100.0), false, 0.0);
    session.drag_to(1200.0, 200.0, 0.0);
    session.release();
    assert!(!session.background_selected());

    // A Theme with none says so.
    let path = Library::new(dir.to_path_buf())
        .create_theme(2400, 1080)
        .unwrap();
    let mut blank = Session::open(path).unwrap();
    blank.press(&[], (5.0, 5.0), false, 0.0);
    blank.release();
    assert!(matches!(
        blank.inspector().unwrap().content,
        Content::Background { file: None, .. }
    ));
    assert!(!blank.edit(Edit::Zoom(2.0)) && !blank.dirty());
}

#[test]
fn a_swapped_background_covers_the_canvas_and_moves_and_zooms_as_one_step_each() {
    let (dir, _) = library("bg-edit");
    let mut session = Session::open(universe(&dir)).unwrap();
    let before = session.theme().background.clone();
    // Half as wide again as the canvas: two thirds of its width shows.
    assert!(session.set_background("media/image/new.jpg", (3600, 1080)));
    assert!(session.background_selected() && session.dirty());
    let window = session.theme().background.placement;
    assert_eq!((window.y, window.height), (0.0, 100.0));
    assert!((window.width - 200.0 / 3.0).abs() < 1e-9);
    assert!((window.x - 100.0 / 6.0).abs() < 1e-9);

    for zoom in [1.5, 2.0] {
        assert!(session.edit(Edit::Zoom(zoom)));
    }
    for x in [1.0, 12.0] {
        assert!(session.edit(Edit::X(x)));
    }
    assert!(session.edit(Edit::Y(500.0)), "held inside the picture");
    let window = session.theme().background.placement;
    assert_eq!((window.x, window.height, window.y), (12.0, 50.0, 50.0));
    assert!(!session.edit(Edit::Y(500.0)), "already there");
    session.commit();

    assert!(session.undo());
    assert_eq!(session.theme().background.placement.y, 25.0, "Y");
    assert!(session.undo());
    assert_ne!(session.theme().background.placement.x, 12.0, "X, one step");
    assert!(session.undo());
    assert_eq!(session.theme().background.placement.height, 100.0, "zoom");
    assert!(session.undo());
    assert_eq!(session.theme().background, before);
    assert!(!session.can_undo() && !session.dirty());
    assert!(session.background_selected(), "undo keeps it selected");
}

/// The colour in the middle of a canvas frame or a JPEG.
fn middle(image: &image::RgbImage) -> [u8; 3] {
    image.get_pixel(image.width() / 2, image.height() / 2).0
}

#[test]
fn the_still_frame_is_saved_in_the_card_picture_without_making_the_theme_unsaved() {
    let (dir, library) = library("bg-still");
    // One second of red, then one of blue.
    let clip = dir.join("clip.mp4");
    let (_, installed) = aioscreen_player::frame_cache::ffmpeg_places(false);
    let ffmpeg =
        aioscreen_player::frame_cache::find_ffmpeg_in(None, std::env::var_os("PATH"), &installed)
            .expect("this test needs ffmpeg on PATH or the Vendor App installed");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y"])
        .args(["-f", "lavfi", "-i", "color=c=red:s=320x144:d=1:r=5"])
        .args(["-f", "lavfi", "-i", "color=c=blue:s=320x144:d=1:r=5"])
        .args(["-filter_complex", "concat=n=2:v=1", "-c:v", "mpeg4"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());

    let mut doc = ThemeDocument::open(universe(&dir)).unwrap();
    for id in ["st21", "st22"] {
        doc.remove(id).unwrap();
    }
    let mut session = Session::open(universe(&dir)).unwrap();
    let relative = library.import_media(&clip).unwrap();
    let size = aioscreen_player::media_size(&library.media_path(&relative), Some(&ffmpeg)).unwrap();
    assert_eq!(size, (320, 144));
    assert!(session.set_background(&relative, size));
    // Saved while the picture could not be drawn: Save stays on offer.
    session.save(library.root(), None).unwrap();
    assert!(!session.unsaved() && session.can_save(), "only the picture");

    let env = CanvasEnv {
        library: library.clone(),
        readings: SharedReadings::new(),
        device: device(),
        screen: None,
        video: VideoOptions {
            rotation: Rotation::NONE,
            ffmpeg: Some(ffmpeg),
            cache_root: dir.join("cache"),
            cache_limit_bytes: 1 << 30,
            fps: 5,
        },
    };
    let (tx, rx) = mpsc::channel();
    let canvas = Canvas::start(env, move |frame| {
        let _ = tx.send(frame);
    });
    let next = || rx.recv_timeout(Duration::from_secs(60)).unwrap();
    canvas.draw(session.theme().clone(), 0);
    let mut frame = next();
    while frame.building.is_some() {
        assert_eq!(frame.frames, 1, "no slider while it builds");
        frame = next();
    }
    assert_eq!(frame.frames, 10);

    assert!(session.set_still_frame(9));
    assert!(!session.dirty() && session.unsaved() && session.can_save());
    canvas.draw(session.theme().clone(), session.still_frame());
    let shown = loop {
        let frame = next();
        let size = (frame.pixels.width(), frame.pixels.height());
        let image =
            image::RgbImage::from_raw(size.0, size.1, frame.pixels.as_bytes().to_vec()).unwrap();
        if middle(&image)[2] > 200 {
            break image;
        }
    };
    assert!(middle(&shown)[0] < 60, "blue");

    let picture = canvas
        .picture(session.theme().clone(), session.still_frame())
        .unwrap();
    let saved = session.save(library.root(), Some(&picture)).unwrap();
    assert!(!saved.copied && !session.can_save());
    let card = library.media_path(session.theme().preview.as_deref().unwrap());
    let card = image::open(card).unwrap().to_rgb8();
    assert!(middle(&card)[2] > 200 && middle(&card)[0] < 60);

    session.set_still_frame(0);
    session.reload().unwrap();
    assert_eq!(
        session.still_frame(),
        9,
        "Cancel goes back to the saved one"
    );
    let reopened = Session::open(session.path()).unwrap();
    assert_eq!(reopened.still_frame(), 9, "kept in the file");
    assert!(!reopened.dirty() && !reopened.can_save());

    // The frame belongs to its file: a swap starts at the first, and undoing
    // one leaves no trace of the frame chosen meanwhile.
    assert!(session.set_background("media/image/other.gif", (320, 144)));
    assert_eq!(session.still_frame(), 0);
    session.set_still_frame(5);
    assert!(session.undo());
    assert_eq!(session.still_frame(), 9);
    assert!(!session.dirty() && !session.can_save());

    // The same after the swap was saved: the undone file keeps its frame.
    assert!(session.set_background("media/image/other.gif", (320, 144)));
    session.set_still_frame(5);
    session.save(library.root(), Some(&picture)).unwrap();
    assert!(session.undo());
    assert_eq!(session.still_frame(), 9);
    session.save(library.root(), Some(&picture)).unwrap();
    assert!(!session.can_save(), "nothing left to write");
    assert_eq!(Session::open(session.path()).unwrap().still_frame(), 9);

    // A change on disk must not drop a frame chosen on the slider.
    session.set_still_frame(3);
    let mut bytes = std::fs::read(session.path()).unwrap();
    bytes.push(b'\n');
    std::fs::write(session.path(), bytes).unwrap();
    assert_eq!(session.disk_changed(), DiskChange::Conflict);
    assert_eq!(session.still_frame(), 3);
}

#[test]
fn an_import_that_is_not_a_picture_leaves_no_copy() {
    let (dir, library) = library("bg-import");
    let folder = dir.join("media/image");
    let count = || std::fs::read_dir(&folder).unwrap().count();
    let before = count();
    let junk = dir.join("junk.png");
    std::fs::write(&junk, b"not a picture").unwrap();
    assert!(import_background(&library, &junk, None).is_err());
    assert_eq!(count(), before);

    let good = dir.join("good.png");
    image::RgbImage::new(30, 20).save(&good).unwrap();
    let (relative, size) = import_background(&library, &good, None).unwrap();
    assert_eq!(size, (30, 20));
    assert!(library.media_path(&relative).is_file());
}
