//! The canvas tools: what the pointer and keys do to the selection and to
//! the document, on a real Vendor App Theme.

mod common;

use aioscreen_player::Bounds;
use aioscreen_theme::{Library, Property, ThemeDocument, Toward};
use aioscreenlite::editor::{Content, Edit, Guide, ItemBox, Mixed, Session};
use common::Scratch;

const UNIVERSE: &str = "46_2400_1080_WatchingUniverse.json";

fn open(name: &str) -> (Scratch, Library, Session) {
    let dir = Scratch::new(&format!("aioscreenlite-tools-{name}"));
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../player/tests/fixtures/library/themes")
        .join(UNIVERSE);
    std::fs::create_dir_all(dir.join("themes")).unwrap();
    std::fs::copy(from, dir.join("themes").join(UNIVERSE)).unwrap();
    let session = Session::open(dir.join("themes").join(UNIVERSE)).unwrap();
    let library = Library::new(dir.to_path_buf());
    (dir, library, session)
}

fn id(session: &Session, short: &str) -> String {
    session
        .theme()
        .widgets
        .iter()
        .find(|w| w.id.ends_with(short))
        .expect("the Item is there")
        .id
        .clone()
}

fn position(session: &Session, id: &str) -> (f64, f64) {
    let w = session.theme().widgets.iter().find(|w| w.id == id).unwrap();
    (w.x, w.y)
}

fn scale(session: &Session, id: &str) -> (f64, f64) {
    let w = session.theme().widgets.iter().find(|w| w.id == id).unwrap();
    (w.scale, w.scale_y)
}

fn order(session: &Session) -> Vec<String> {
    session
        .theme()
        .widgets
        .iter()
        .map(|w| w.id.clone())
        .collect()
}

fn item_box(id: &str, left: f64, top: f64, width: f64, height: f64) -> ItemBox {
    ItemBox {
        id: id.into(),
        label: id.into(),
        bounds: Bounds {
            left,
            top,
            width,
            height,
        },
        placeholder: false,
    }
}

/// Boxes of st01 and st02 of the fixture, and of st07 to the right.
fn boxes(session: &Session) -> Vec<ItemBox> {
    ["st01", "st02", "st07"]
        .into_iter()
        .zip([(67.0, 802.0), (67.0, 852.0), (413.0, 802.0)])
        .map(|(short, (x, y))| item_box(&id(session, short), x, y, 100.0, 40.0))
        .collect()
}

#[test]
fn ctrl_click_and_a_dragged_box_select_several_items() {
    let (_dir, _, mut s) = open("select");
    let boxes = boxes(&s);
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.release();
    s.press(&boxes, (100.0, 870.0), true, 0.0);
    s.release();
    assert_eq!(s.selection(), [boxes[0].id.clone(), boxes[1].id.clone()]);
    s.press(&boxes, (100.0, 870.0), true, 0.0);
    s.release();
    assert_eq!(s.selection(), [boxes[0].id.clone()]);

    s.press(&boxes, (30.0, 780.0), false, 0.0);
    assert!(!s.drag_to(440.0, 815.0, 0.0), "a box edits nothing");
    assert!(s.marquee().is_some());
    s.release();
    assert!(s.marquee().is_none());
    assert_eq!(s.selection(), [boxes[0].id.clone(), boxes[2].id.clone()]);
    assert!(!s.dirty());
}

#[test]
fn a_group_move_keeps_the_items_together_and_undoes_as_one_step() {
    let (_dir, _, mut s) = open("group");
    let boxes = boxes(&s);
    let (a, b) = (boxes[0].id.clone(), boxes[1].id.clone());
    let before = (position(&s, &a), position(&s, &b));
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.release();
    s.press(&boxes, (100.0, 870.0), true, 0.0);
    for step in [10.0, 25.0, 50.0] {
        assert!(s.drag_to(100.0 + step, 870.0 + step, 0.0));
    }
    s.release();
    assert_eq!(position(&s, &a), (before.0 .0 + 50.0, before.0 .1 + 50.0));
    assert_eq!(position(&s, &b), (before.1 .0 + 50.0, before.1 .1 + 50.0));
    assert!(s.undo());
    assert_eq!((position(&s, &a), position(&s, &b)), before);
    assert!(!s.can_undo());
    assert!(!s.dirty());
}

#[test]
fn a_click_on_one_of_the_selection_selects_it_alone_and_a_drag_does_not() {
    let (_dir, _, mut s) = open("click");
    let boxes = boxes(&s);
    let pick_two = |s: &mut Session| {
        s.press(&boxes, (100.0, 810.0), false, 0.0);
        s.release();
        s.press(&boxes, (100.0, 870.0), true, 0.0);
        s.release();
    };
    pick_two(&mut s);
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.release();
    assert_eq!(s.selection(), [boxes[0].id.clone()]);
    pick_two(&mut s);
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.drag_to(130.0, 810.0, 0.0);
    s.release();
    assert_eq!(s.selection().len(), 2);
}

#[test]
fn a_dragged_item_snaps_to_the_others_and_the_canvas_unless_told_not_to() {
    let (_dir, _, mut s) = open("snap");
    let boxes = boxes(&s);
    let a = boxes[0].id.clone();
    let (x, y) = position(&s, &a);
    // st01's left edge comes within 5 px of st07's, 346 px to the right.
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.drag_to(100.0 + 343.0, 810.0, 8.0);
    assert_eq!(position(&s, &a), (x + 346.0, y));
    assert!(s.guides().contains(&Guide {
        vertical: true,
        at: 413.0
    }));
    // The same place with snapping off (Alt).
    s.drag_to(100.0 + 343.0, 810.0, 0.0);
    assert_eq!(position(&s, &a), (x + 343.0, y));
    assert!(s.guides().is_empty());
    // The canvas centre takes the box's centre (117 from its left edge).
    s.drag_to(100.0 + 1200.0 - 117.0 + 4.0, 810.0, 8.0);
    assert_eq!(position(&s, &a).0, x + 1200.0 - 117.0);
    assert!(s.guides().contains(&Guide {
        vertical: true,
        at: 1200.0
    }));
    s.release();
    assert!(s.guides().is_empty());
    assert!(s.undo());
    assert_eq!(position(&s, &a), (x, y));
}

#[test]
fn a_corner_handle_scales_about_the_centre_as_one_step() {
    let (_dir, _, mut s) = open("scale");
    let boxes = boxes(&s);
    let a = boxes[0].id.clone();
    let at = position(&s, &a);
    s.press(&boxes, (100.0, 810.0), false, 8.0);
    s.release();
    // The bottom right corner of the 100 by 40 box, dragged to twice as far
    // from its centre (117, 822).
    s.press(&boxes, (167.0, 842.0), false, 8.0);
    assert!(s.drag_to(192.0, 852.0, 0.0));
    assert!(s.drag_to(217.0, 862.0, 0.0));
    s.release();
    assert_eq!(scale(&s, &a), (2.0, 2.0));
    assert_eq!(position(&s, &a), at, "scaling is about the centre");
    assert!(s.undo());
    assert_eq!(scale(&s, &a), (1.0, 1.0));
    assert!(!s.can_undo());
}

#[test]
fn nudging_moves_the_whole_selection() {
    let (_dir, _, mut s) = open("nudge");
    let boxes = boxes(&s);
    let (a, b) = (boxes[0].id.clone(), boxes[1].id.clone());
    let before = (position(&s, &a), position(&s, &b));
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.release();
    s.press(&boxes, (100.0, 870.0), true, 0.0);
    s.release();
    assert!(s.nudge(10, -1));
    assert_eq!(position(&s, &a), (before.0 .0 + 10.0, before.0 .1 - 1.0));
    assert_eq!(position(&s, &b), (before.1 .0 + 10.0, before.1 .1 - 1.0));
    s.undo();
    assert!(!s.dirty());
}

#[test]
fn delete_duplicate_and_paste_each_undo_as_one_step_and_save() {
    let (dir, library, mut s) = open("clipboard");
    let count = order(&s).len();
    let (one, two) = (id(&s, "st01"), id(&s, "st02"));
    s.select(Some(one.clone()));
    s.toggle(&two);

    assert!(s.duplicate().unwrap());
    assert_eq!(order(&s).len(), count + 2);
    assert_eq!(s.selection().len(), 2, "the copies are selected");
    assert!(!s.selection().contains(&one));
    let copy = s.selection()[0].clone();
    let (x, y) = position(&s, &one);
    assert_eq!(position(&s, &copy), (x + 20.0, y + 20.0));
    s.undo();
    assert_eq!(order(&s).len(), count);
    assert!(!s.can_undo());

    s.select(Some(one.clone()));
    assert_eq!(s.copy(), 1);
    assert!(s.delete().unwrap());
    assert!(!order(&s).contains(&one));
    assert!(s.selection().is_empty());
    assert!(s.paste().unwrap());
    let first = s.selection()[0].clone();
    assert_eq!(position(&s, &first), (x + 20.0, y + 20.0));
    assert!(s.paste().unwrap());
    let second = s.selection()[0].clone();
    assert_eq!(position(&s, &second), (x + 40.0, y + 40.0));
    assert_eq!(order(&s).last(), Some(&second), "a paste lands on top");

    let saved = s.save(library.root(), None).unwrap();
    let on_disk = ThemeDocument::open(saved.path).unwrap();
    let ids: Vec<_> = on_disk
        .theme()
        .widgets
        .iter()
        .map(|w| w.id.clone())
        .collect();
    assert_eq!(ids.len(), count + 1);
    assert!(ids.contains(&first) && ids.contains(&second) && !ids.contains(&one));
    let original = ThemeDocument::open(dir.join("themes").join(UNIVERSE)).unwrap();
    assert_eq!(original.theme().widgets.len(), count);
}

#[test]
fn bring_forward_send_back_and_a_dragged_layer_change_the_draw_order() {
    let (_dir, _, mut s) = open("order");
    let start = order(&s);
    let (a, b) = (start[0].clone(), start[1].clone());
    s.select(Some(a.clone()));
    s.toggle(&b);
    assert!(s.reorder(Toward::Front));
    assert_eq!(order(&s)[..3], [start[2].clone(), a.clone(), b.clone()]);
    assert!(s.reorder(Toward::Back));
    assert_eq!(order(&s), start);
    assert!(!s.reorder(Toward::Back), "already at the back");

    // The layer list is top first: the backmost Item dropped on row 0.
    assert!(s.move_layer(&a, 0));
    assert_eq!(order(&s).last(), Some(&a));
    assert_eq!(s.layers()[0].id, a);
    assert!(s.undo());
    assert_eq!(order(&s), start);
    // Back down onto the bottom row.
    let top = start.last().unwrap().clone();
    assert!(s.move_layer(&top, start.len() - 1));
    assert_eq!(order(&s)[0], top);
}

#[test]
fn an_item_the_player_cannot_draw_moves_scales_and_deletes() {
    let (dir, _, _) = open("placeholder");
    let path = dir.join("themes").join(UNIVERSE);
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["children"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "1796861900099_pic1", "type": "picture", "tx": 0, "ty": 0, "scale": [1, 1],
            "children": { "x": 100, "y": 100, "width": 200, "height": 200 },
        }));
    std::fs::write(&path, serde_json::to_string(&json).unwrap()).unwrap();
    let mut s = Session::open(&path).unwrap();
    let picture = "1796861900099_pic1";
    let boxes = vec![item_box(picture, 100.0, 100.0, 200.0, 200.0)];
    s.press(&boxes, (200.0, 200.0), false, 0.0);
    s.drag_to(230.0, 200.0, 0.0);
    s.release();
    assert_eq!(position(&s, picture), (130.0, 100.0));
    assert!(s.delete().unwrap());
    assert!(!order(&s).iter().any(|i| i == picture));
}

#[test]
fn a_handle_never_jumps_and_a_small_item_can_still_be_dragged() {
    let (_dir, _, mut s) = open("handle");
    let boxes = boxes(&s);
    let a = boxes[0].id.clone();
    let at = position(&s, &a);
    s.select(Some(a.clone()));
    // Taken 6 px outside the corner, the size follows only what moves.
    s.press(&boxes, (61.0, 796.0), false, 8.0);
    assert!(!s.drag_to(61.0, 796.0, 0.0));
    assert_eq!(scale(&s, &a), (1.0, 1.0));
    s.release();
    // A box smaller than the handles: its middle still drags it.
    let small = vec![item_box(&a, 67.0, 802.0, 24.0, 24.0)];
    s.press(&small, (79.0, 814.0), false, 19.0);
    s.drag_to(99.0, 814.0, 0.0);
    s.release();
    assert_eq!(position(&s, &a), (at.0 + 20.0, at.1));
    assert_eq!(scale(&s, &a), (1.0, 1.0));
}

#[test]
fn a_drag_back_to_where_it_began_is_no_step() {
    let (_dir, _, mut s) = open("nothing");
    let boxes = boxes(&s);
    s.press(&boxes, (100.0, 810.0), false, 0.0);
    s.drag_to(150.0, 810.0, 0.0);
    s.drag_to(100.0, 810.0, 0.0);
    s.release();
    assert!(!s.can_undo());
    assert!(!s.dirty());
}

#[test]
fn the_inspector_blanks_what_differs_and_edits_every_selected_item() {
    let (_dir, _, mut s) = open("shared");
    // st01 is the text "CPU", st07 the text "GPU": same style, x apart.
    let (one, two) = (id(&s, "st01"), id(&s, "st07"));
    s.select(Some(one.clone()));
    s.toggle(&two);
    let both = s.inspector().unwrap();
    assert!(both.mixed.contains(&Mixed::X) && both.mixed.contains(&Mixed::Text));
    assert!(!both.mixed.contains(&Mixed::Y) && !both.mixed.contains(&Mixed::Size));
    assert!(matches!(both.content, Content::Text(_)));

    assert!(s.edit(Edit::Set(Property::Size(50.0))));
    assert!(s.edit(Edit::Set(Property::Size(60.0))));
    let size = |s: &Session, id: &str| {
        let w = s.theme().widgets.iter().find(|w| w.id == id).unwrap();
        w.font_size
    };
    assert_eq!((size(&s, &one), size(&s, &two)), (60.0, 60.0));
    assert!(!s.inspector().unwrap().mixed.contains(&Mixed::Size));
    assert!(s.undo());
    assert!(!s.can_undo(), "one step for both Items and both keystrokes");

    // A reading and a text share position and style, not content.
    s.toggle(&id(&s, "st02"));
    let mixed = s.inspector().unwrap();
    assert_eq!(mixed.content, Content::None);
    assert!(mixed.style.is_some());
    assert!(mixed.mixed.contains(&Mixed::Size));
}

#[test]
fn scale_is_blank_when_only_the_heights_differ() {
    let (dir, _library, session) = open("mixed-scale");
    let (one, two) = (id(&session, "st01"), id(&session, "st07"));
    let path = dir.join("themes").join(UNIVERSE);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let items = json["children"].as_array_mut().unwrap();
    items.iter_mut().find(|i| i["id"] == two.as_str()).unwrap()["scale"] =
        serde_json::json!([1, 2]);
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

    let mut session = Session::open(path).unwrap();
    session.select(Some(one.clone()));
    session.toggle(&two);
    assert!(session.inspector().unwrap().mixed.contains(&Mixed::Scale));
}
