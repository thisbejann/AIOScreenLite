//! Editing Themes, over copies of the real fixtures. Every test works in its
//! own temporary folder, removed when the test ends.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use aioscreen_theme::{
    Align, EditError, Library, NewItem, Property, ThemeDocument, Toward, Widget, WidgetKind,
};
use serde_json::Value;

const WATCHING_UNIVERSE: &str = "46_2400_1080_WatchingUniverse_clock.json";
const SMALL_GROUPS: &str = "23_480_340_small_theme_groups.json";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library/themes")
}

/// A library folder under the system temp dir, removed on drop.
struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn with(files: &[&str]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "aioscreen-theme-edit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let sandbox = Self { root };
        fs::create_dir_all(sandbox.themes()).unwrap();
        for file in files {
            fs::copy(fixtures().join(file), sandbox.themes().join(file)).unwrap();
        }
        sandbox
    }

    fn themes(&self) -> PathBuf {
        self.root.join("themes")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.themes().join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.themes())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // A test may leave a read-only file behind when it fails midway.
        if let Ok(entries) = fs::read_dir(self.themes()) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    let mut perms = meta.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(entry.path(), perms);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// The paths of the leaves that differ between two documents.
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

fn saved_copies(sandbox: &Sandbox, before: &[String]) -> Vec<String> {
    sandbox
        .names()
        .into_iter()
        .filter(|n| !before.contains(n))
        .collect()
}

#[test]
fn opening_and_writing_back_loses_nothing() {
    let mut types = Vec::new();
    for entry in fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        let Ok(doc) = ThemeDocument::open(&path) else {
            continue; // 99_broken.json
        };
        let mut original = read_json(&path);
        let mut written: Value = serde_json::from_str(&doc.to_json_string()).unwrap();
        let layered = |w: &Widget| matches!(w.kind, WidgetKind::Arc(_) | WidgetKind::Block(_));
        if doc.theme().widgets.iter().any(layered) {
            // Listed anew in drawing order, each Item as it was.
            for json in [&mut original, &mut written] {
                let items = json["children"].as_array_mut().unwrap();
                items.sort_by_key(|item| item["id"].to_string());
            }
        }
        // A fixed text says how it is shown: the Vendor App ignores its `align`.
        let items = original.get_mut("children").and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if item["type"] == "text" && item["children"]["align"].is_string() {
                item["children"]["align"] = "left".into();
            }
        }
        assert_eq!(written, original, "{}", path.display());
        types.extend(doc.theme().widgets.iter().map(|w| w.item_type.clone()));
    }
    for kept in ["arc", "group", "media", "block", "progress"] {
        assert!(
            types.iter().any(|t| t == kept),
            "no fixture Item of type {kept}"
        );
    }
}

#[test]
fn every_item_is_listed_whether_or_not_it_is_drawn() {
    let doc = ThemeDocument::open(fixtures().join(SMALL_GROUPS)).unwrap();
    let listed = doc.theme().widgets.len();
    let in_file = doc.json()["children"].as_array().unwrap().len();
    assert_eq!(listed, in_file);
    let block = doc.item("sihC").unwrap();
    assert_eq!(block.item_type, "block");
    assert_eq!(block.size, Some((479.0, 48.0)));
}

#[test]
fn a_move_changes_the_style_position_and_nothing_else() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let mut doc = ThemeDocument::open(sandbox.file(WATCHING_UNIVERSE)).unwrap();
    let before = doc.json().clone();
    doc.move_item("st02", 100.0, 200.0).unwrap();

    assert_eq!(
        differences(&before, doc.json()),
        ["/children/1/children/x", "/children/1/children/y"]
    );
    let moved = doc.item("st02").unwrap();
    assert_eq!((moved.x, moved.y), (100.0, 200.0));
    assert_eq!(doc.json()["children"][1]["children"]["x"], 100);
    assert_eq!(doc.json()["children"][1]["tx"], before["children"][1]["tx"]);
}

#[test]
fn a_move_is_in_canvas_coordinates_so_the_item_offset_is_subtracted() {
    let mut doc = ThemeDocument::open(fixtures().join(SMALL_GROUPS)).unwrap();
    // The block sits at style x 80 with tx -81: canvas x -1.
    assert_eq!(doc.item("sihC").unwrap().x, -1.0);
    doc.move_item("sihC", 10.0, 20.5).unwrap();
    let item = &doc.json()["children"][0];
    assert_eq!(item["children"]["x"], 91);
    assert_eq!(item["children"]["y"], serde_json::json!(20.5 - 292.0));
    assert_eq!(
        (item["tx"].as_i64(), item["ty"].as_i64()),
        (Some(-81), Some(292))
    );
    let moved = doc.item("sihC").unwrap();
    assert_eq!((moved.x, moved.y), (10.0, 20.5));
}

#[test]
fn a_vendor_group_is_listed_but_cannot_be_moved() {
    let groups = "23_480_340_small_theme_groups.json";
    let sandbox = Sandbox::with(&[groups]);
    let mut doc = ThemeDocument::open(sandbox.file(groups)).unwrap();
    assert_eq!(doc.item("tnUh").unwrap().item_type, "group");
    let err = doc.move_item("tnUh", 10.0, 10.0).unwrap_err();
    assert!(matches!(err, EditError::NotMovable(id) if id == "1749213387000_tnUh"));
    assert!(!doc.undo(), "a refused move is not an edit");
}

#[test]
fn an_item_without_a_style_object_cannot_be_moved() {
    let sandbox = Sandbox::with(&[]);
    let path = sandbox.file("1_100_100_x_a.json");
    fs::write(
        &path,
        r#"{"id":"a","deviceWidth":100,"deviceHeight":100,"children":[
            {"id":"1_grp","type":"group","children":[{"id":"1_in"}],"tx":3,"ty":4}]}"#,
    )
    .unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    assert_eq!(doc.theme().widgets.len(), 1, "the group is still listed");
    assert_eq!(doc.item("grp").unwrap().x, 3.0);
    let err = doc.move_item("grp", 1.0, 1.0).unwrap_err();
    assert!(matches!(err, EditError::NotMovable(id) if id == "1_grp"));
}

#[test]
fn undo_and_redo_walk_the_edits_and_a_new_edit_ends_redo() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let mut doc = ThemeDocument::open(sandbox.file(WATCHING_UNIVERSE)).unwrap();
    let start = doc.json().clone();
    assert!(!doc.undo(), "nothing to undo yet");

    doc.move_item("st02", 100.0, 200.0).unwrap();
    let first = doc.json().clone();
    doc.move_item("st02", 300.0, 400.0).unwrap();

    assert!(doc.undo());
    assert_eq!(doc.json(), &first);
    assert_eq!(doc.item("st02").unwrap().x, 100.0);
    assert!(doc.undo());
    assert_eq!(doc.json(), &start);
    assert!(!doc.undo());

    assert!(doc.redo());
    assert_eq!(doc.json(), &first);

    doc.move_item("st03", 5.0, 6.0).unwrap();
    assert!(!doc.redo(), "a new edit ends the redo line");
}

#[test]
fn items_are_found_by_id_or_by_the_end_of_it() {
    let doc = ThemeDocument::open(fixtures().join(WATCHING_UNIVERSE)).unwrap();
    assert_eq!(doc.item("st02").unwrap().id, "1796861900002_st02");
    assert_eq!(
        doc.item("1796861900002_st02").unwrap().id,
        "1796861900002_st02"
    );
    match doc.item("1").unwrap_err() {
        EditError::Ambiguous { matches, .. } => {
            assert_eq!(
                matches,
                [
                    "1796861900001_st01",
                    "1796861900011_st11",
                    "1796861900021_st21"
                ]
            );
        }
        other => panic!("expected Ambiguous, got {other}"),
    }
    assert!(matches!(doc.item("nope"), Err(EditError::NoSuchItem(q)) if q == "nope"));
    assert!(matches!(doc.item(""), Err(EditError::NoSuchItem(_))));
}

#[test]
fn an_item_without_a_type_is_still_listed_and_movable() {
    let sandbox = Sandbox::with(&[]);
    let path = sandbox.file("1_100_100_x_a.json");
    fs::write(
        &path,
        r#"{"id":"a","deviceWidth":100,"deviceHeight":100,"children":[
            {"id":"1_odd","children":{"x":5,"y":6}}]}"#,
    )
    .unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    assert_eq!(doc.item("odd").unwrap().item_type, "");
    assert_eq!(doc.move_item("odd", 7.0, 8.0).unwrap(), "1_odd");
    assert_eq!(
        (doc.item("odd").unwrap().x, doc.item("odd").unwrap().y),
        (7.0, 8.0)
    );
}

#[test]
fn the_first_save_of_a_vendor_theme_makes_an_edited_copy() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE, "41_2400_1080_Space.json"]);
    let original_path = sandbox.file(WATCHING_UNIVERSE);
    let original_bytes = fs::read(&original_path).unwrap();
    let before = sandbox.names();

    let mut doc = ThemeDocument::open(&original_path).unwrap();
    assert!(!doc.is_ours());
    doc.move_item("st02", 100.0, 200.0).unwrap();
    let saved = doc.save().unwrap();

    assert!(saved.copied);
    assert_eq!(saved.label, "WatchingUniverse (edited)");
    assert_eq!(fs::read(&original_path).unwrap(), original_bytes);
    let added = saved_copies(&sandbox, &before);
    assert_eq!(added.len(), 1, "{added:?}");
    let json = read_json(&sandbox.file(&added[0]));
    let id = json["id"].as_str().unwrap();
    let (millis, letters) = id.split_once('_').unwrap();
    assert!(millis.chars().all(|c| c.is_ascii_digit()) && !millis.is_empty());
    assert!(letters.len() == 4 && letters.chars().all(|c| c.is_ascii_alphabetic()));
    assert_ne!(id, "1796860656000_SIGI");
    assert_eq!(
        added[0],
        format!("47_2400_1080_WatchingUniverse (edited)_{id}.json")
    );
    assert_eq!(json["label"], "WatchingUniverse (edited)");
    assert_eq!(json["title"], millis);
    assert_eq!(json["aioscreenlite"]["editedFrom"], "1796860656000_SIGI");
    assert_eq!(json["children"][1]["children"]["x"], 100);
    assert_eq!(saved.path, sandbox.file(&added[0]));
    assert_eq!(doc.path(), saved.path);
    assert!(doc.is_ours());
    assert_eq!(doc.theme().id, id);
}

#[test]
fn later_saves_go_in_place_and_a_second_copy_gets_the_next_name() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let original_path = sandbox.file(WATCHING_UNIVERSE);
    let before = sandbox.names();

    let mut doc = ThemeDocument::open(&original_path).unwrap();
    doc.move_item("st02", 100.0, 200.0).unwrap();
    let first = doc.save().unwrap();
    let after_first = sandbox.names();

    doc.move_item("st02", 7.0, 8.0).unwrap();
    let again = doc.save().unwrap();
    assert!(!again.copied);
    assert_eq!(again.path, first.path);
    assert_eq!(sandbox.names(), after_first, "no new file");
    assert_eq!(read_json(&first.path)["children"][1]["children"]["x"], 7);

    let mut other = ThemeDocument::open(&original_path).unwrap();
    other.move_item("st03", 1.0, 2.0).unwrap();
    let second = other.save().unwrap();
    assert!(second.copied);
    assert_eq!(second.label, "WatchingUniverse (edited 2)");
    let added = saved_copies(&sandbox, &after_first);
    assert_eq!(added.len(), 1);
    assert!(added[0].starts_with("48_2400_1080_WatchingUniverse (edited 2)_"));
    assert_eq!(before.len() + 2, sandbox.names().len());
}

#[test]
fn a_label_with_path_characters_is_safe_in_the_file_name() {
    let sandbox = Sandbox::with(&[]);
    let path = sandbox.file("5_100_100_x_a.json");
    fs::write(
        &path,
        r#"{"id":"a","label":"a/b:c","deviceWidth":100,"deviceHeight":100,"children":[]}"#,
    )
    .unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    let saved = doc.save().unwrap();
    let name = saved
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with("6_100_100_a_b_c (edited)_"), "{name}");
}

#[test]
#[cfg(windows)]
fn a_failed_write_leaves_the_old_file_whole() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let mut doc = ThemeDocument::open(sandbox.file(WATCHING_UNIVERSE)).unwrap();
    doc.move_item("st02", 100.0, 200.0).unwrap();
    let copy = doc.save().unwrap().path;
    let bytes = fs::read(&copy).unwrap();
    let names = sandbox.names();

    let mut perms = fs::metadata(&copy).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&copy, perms).unwrap();
    doc.move_item("st02", 300.0, 400.0).unwrap();
    let result = doc.save();
    let mut perms = fs::metadata(&copy).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    fs::set_permissions(&copy, perms).unwrap();

    assert!(result.is_err());
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    assert_eq!(sandbox.names(), names, "no temporary file left behind");
}

#[test]
fn a_theme_file_is_found_by_id_or_label_and_unknown_names_fail() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE, "41_2400_1080_Space.json"]);
    let library = Library::new(&sandbox.root);
    let expected = sandbox.file(WATCHING_UNIVERSE);
    assert_eq!(library.theme_file("watchinguniverse").unwrap(), expected);
    assert_eq!(library.theme_file("1796860656000_SIGI").unwrap(), expected);
    assert!(library.theme_file("nothing like it").is_err());
}

#[test]
fn a_theme_id_with_a_path_in_it_places_no_picture() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let path = sandbox.file(WATCHING_UNIVERSE);
    let mut json: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    json["id"] = "../../../escaped".into();
    json["aioscreenlite"] = serde_json::json!({ "editedFrom": "x" });
    fs::write(&path, json.to_string()).unwrap();

    let mut doc = ThemeDocument::open(&path).unwrap();
    let saved = doc.save_with_preview(&sandbox.root, b"x", 0);
    assert!(matches!(saved, Err(EditError::Io(..))), "{saved:?}");
    assert!(!sandbox.root.join("escaped.jpg").exists());
}

#[test]
fn a_blank_theme_is_laid_out_as_the_vendor_lays_one_out() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let library = Library::new(&sandbox.root);
    let path = library.create_theme(2400, 1080).unwrap();

    let json = read_json(&path);
    let id = json["id"].as_str().unwrap().to_owned();
    let millis = id.split_once('_').unwrap().0;
    assert_eq!(
        path,
        sandbox.file(&format!("47_2400_1080_New Theme_{id}.json"))
    );
    assert_eq!(
        json.as_object().unwrap().keys().collect::<Vec<_>>(),
        [
            "deviceWidth",
            "deviceHeight",
            "title",
            "bgConfig",
            "bgMedia",
            "id",
            "label",
            "children",
            "aioscreenlite"
        ]
    );
    assert_eq!(json["title"], millis);
    assert_eq!(json["bgConfig"], serde_json::json!({}));
    assert_eq!(json["aioscreenlite"], serde_json::json!({}));

    let mut doc = ThemeDocument::open(&path).unwrap();
    assert!(doc.is_ours());
    assert_eq!((doc.theme().width, doc.theme().height), (2400, 1080));
    assert!(doc.theme().widgets.is_empty());
    assert!(doc.theme().background.media.is_none());
    let saved = doc.save().unwrap();
    assert!(!saved.copied, "a blank Theme saves in place");
    assert_eq!(saved.path, path);

    for n in [2, 3] {
        let next = library.create_theme(2400, 1080).unwrap();
        let label = ThemeDocument::open(next).unwrap().theme().label.clone();
        assert_eq!(label, format!("New Theme {n}"));
    }
}

#[test]
fn a_rename_moves_the_file_and_keeps_the_number_and_id() {
    let sandbox = Sandbox::with(&[]);
    let library = Library::new(&sandbox.root);
    let path = library.create_theme(2400, 1080).unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    let id = doc.theme().id.clone();

    doc.rename("  Night Clock  ").unwrap();
    assert_eq!(doc.theme().label, "Night Clock");
    assert_eq!(doc.path(), path, "the file moves when saved");
    let saved = doc.save().unwrap();
    let expected = format!("1_2400_1080_Night Clock_{id}.json");
    assert_eq!(sandbox.names(), [expected.as_str()]);
    assert_eq!(saved.path, sandbox.file(&expected));
    assert_eq!(doc.path(), saved.path);
    assert_eq!(read_json(&saved.path)["label"], "Night Clock");
    assert_eq!(read_json(&saved.path)["id"], id.as_str());

    // A change of case only.
    doc.rename("night clock").unwrap();
    doc.save().unwrap();
    assert_eq!(
        sandbox.names(),
        [format!("1_2400_1080_night clock_{id}.json")]
    );

    // The rename is an edit, so it undoes.
    doc.rename("Other").unwrap();
    assert!(doc.undo());
    assert_eq!(doc.theme().label, "night clock");
}

#[test]
fn undoing_a_rename_never_replaces_another_file_of_the_same_id() {
    let sandbox = Sandbox::with(&[]);
    let library = Library::new(&sandbox.root);
    let first = library.create_theme(2400, 1080).unwrap();
    let id = ThemeDocument::open(&first).unwrap().theme().id.clone();
    // A backup made in Explorer: same number, name and id.
    let name = first.file_name().unwrap().to_string_lossy().into_owned();
    let copy = sandbox.file(&name.replace(".json", " - Copy.json"));
    fs::copy(&first, &copy).unwrap();
    let bytes = fs::read(&first).unwrap();

    let mut doc = ThemeDocument::open(&copy).unwrap();
    doc.rename("Test").unwrap();
    doc.save().unwrap();
    assert!(doc.undo());
    let saved = doc.save().unwrap();

    assert_eq!(fs::read(&first).unwrap(), bytes, "the other file is kept");
    assert_eq!(
        saved.path,
        sandbox.file(&format!("2_2400_1080_New Theme_{id}.json"))
    );
    assert_eq!(sandbox.names().len(), 2);
}

#[test]
fn a_renamed_theme_whose_file_is_gone_is_written_again() {
    let sandbox = Sandbox::with(&[]);
    let path = Library::new(&sandbox.root)
        .create_theme(2400, 1080)
        .unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    doc.rename("Back").unwrap();
    assert_eq!(doc.saved_label(), "New Theme");
    fs::remove_file(&path).unwrap();
    let saved = doc.save().unwrap();
    assert_eq!(doc.saved_label(), "Back");
    assert_eq!(read_json(&saved.path)["label"], "Back");
    assert_eq!(sandbox.names().len(), 1);
}

#[test]
fn a_name_another_theme_has_is_refused_and_so_is_an_empty_one() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE, "41_2400_1080_Space.json"]);
    let library = Library::new(&sandbox.root);
    let path = library.create_theme(2400, 1080).unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();

    let err = doc.rename("watchinguniverse").unwrap_err();
    assert!(err.to_string().contains("already a Theme"), "{err}");
    assert!(doc.rename("   ").is_err());
    assert!(doc.rename(&"x".repeat(101)).is_err());
    // Two UTF-16 units each.
    assert!(doc.rename(&"\u{1f600}".repeat(51)).is_err());
    assert_eq!(doc.theme().label, "New Theme");
    assert!(!doc.can_undo(), "a refused name is not an edit");
    doc.rename("New Theme").unwrap();
    assert!(!doc.can_undo(), "the same name is not an edit");

    // A Vendor original keeps its name beside the copy, so even a change of
    // case would make two Themes of one name.
    let mut vendor = ThemeDocument::open(sandbox.file(WATCHING_UNIVERSE)).unwrap();
    assert!(vendor.rename("watchinguniverse").is_err());
}

#[test]
fn renaming_a_vendor_theme_names_the_edited_copy_and_leaves_the_original() {
    let sandbox = Sandbox::with(&[WATCHING_UNIVERSE]);
    let original = sandbox.file(WATCHING_UNIVERSE);
    let bytes = fs::read(&original).unwrap();
    let mut doc = ThemeDocument::open(&original).unwrap();
    doc.rename("Stars").unwrap();
    let saved = doc.save().unwrap();

    assert!(saved.copied);
    assert_eq!(saved.label, "Stars");
    assert_eq!(fs::read(&original).unwrap(), bytes);
    let id = doc.theme().id.clone();
    assert_eq!(
        saved.path,
        sandbox.file(&format!("47_2400_1080_Stars_{id}.json"))
    );
}

#[test]
fn a_name_the_vendor_app_would_read_as_a_theme_type_is_safe_in_the_file_name() {
    let sandbox = Sandbox::with(&[]);
    let path = Library::new(&sandbox.root)
        .create_theme(2400, 1080)
        .unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    doc.rename("@lcd a/@led me@home").unwrap();
    let saved = doc.save().unwrap();
    let name = saved
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        name.starts_with("1_2400_1080__lcd a__led me@home_"),
        "{name}"
    );
    assert_eq!(doc.theme().label, "@lcd a/@led me@home", "the name is kept");
}

#[test]
#[cfg(windows)]
fn a_rename_that_cannot_be_written_leaves_the_file_as_it_was() {
    let sandbox = Sandbox::with(&[]);
    let library = Library::new(&sandbox.root);
    let path = library.create_theme(2400, 1080).unwrap();
    let mut doc = ThemeDocument::open(&path).unwrap();
    doc.rename("Moved").unwrap();
    let id = doc.theme().id.clone();
    // A folder in the way of the new name.
    fs::create_dir(sandbox.file(&format!("1_2400_1080_Moved_{id}.json"))).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(doc.save().is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(doc.path(), path);
}

/// A Vendor original whose label sits on two blocks: the first of the list
/// is the one on top (issue #58).
fn stacked(sandbox: &Sandbox) -> PathBuf {
    let path = sandbox.file("70_2400_1080_Stacked.json");
    let item = |id: &str, kind: &str, index: u32| {
        serde_json::json!({ "id": id, "type": kind, "index": index, "children": {
            "x": 0, "y": 0, "width": 200, "height": 60, "text": id,
            "backgroundColor": ["1,2,3,1"],
        }})
    };
    let json = serde_json::json!({
        "id": "STACK", "label": "Stacked", "deviceWidth": 2400, "deviceHeight": 1080,
        "children": [item("1_top", "block", 1), item("1_low", "block", 2), item("1_txt", "text", 0),
            { "id": "1_lost", "type": "text", "parentId": "gone", "children": {} }],
    });
    fs::write(&path, json.to_string()).unwrap();
    path
}

fn ids(doc: &ThemeDocument) -> Vec<&str> {
    doc.theme().widgets.iter().map(|w| w.id.as_str()).collect()
}

#[test]
fn a_theme_with_blocks_opens_and_saves_in_drawing_order() {
    let sandbox = Sandbox::with(&[]);
    let path = stacked(&sandbox);
    let mut doc = ThemeDocument::open(&path).unwrap();
    assert_eq!(ids(&doc), ["1_lost", "1_low", "1_top", "1_txt"]);

    // The edits' own idea of on top and in front holds for it.
    let added = doc.add(NewItem::Text("new".into()), 5.0, 5.0).unwrap();
    assert!(doc.reorder("1_low", Toward::Front).unwrap());
    let edited = ["1_lost", "1_top", "1_low", "1_txt", added.as_str()];
    assert_eq!(ids(&doc), edited);

    // The Edited Copy is ours, so it reads back as it was laid out.
    let copy = doc.save().unwrap().path;
    assert_ne!(copy, path);
    assert_eq!(ids(&ThemeDocument::open(&copy).unwrap()), edited);
}

/// The Vendor App never moves a fixed text by its `align` (issue #65): the
/// text starts at `x`, whatever `align` says. A reading does move.
#[test]
fn a_vendor_text_starts_at_x_and_ours_follows_its_align() {
    let sandbox = Sandbox::with(&[]);
    let path = sandbox.file("71_480_480_Labels.json");
    let item = |id: &str, kind: &str, align: &str| {
        serde_json::json!({ "id": id, "type": kind, "children": {
            "x": 100, "y": 50, "text": id, "dataSource": "cpuLayout_temperature", "align": align,
        }})
    };
    let json = serde_json::json!({
        "id": "LABELS", "label": "Labels", "deviceWidth": 480, "deviceHeight": 480,
        "children": [item("1_mid", "text", "center"), item("1_end", "text", "right"),
            item("1_num", "data", "center")],
    });
    fs::write(&path, json.to_string()).unwrap();
    let aligns = |doc: &ThemeDocument| -> Vec<Align> {
        doc.theme().widgets.iter().map(|w| w.align).collect()
    };
    let mut doc = ThemeDocument::open(&path).unwrap();
    assert_eq!(aligns(&doc), [Align::Left, Align::Left, Align::Center]);

    // The Edited Copy keeps what was shown, and the text aligned since.
    doc.set("1_end", &[Property::Align(Align::Right)]).unwrap();
    let edited = [Align::Left, Align::Right, Align::Center];
    assert_eq!(aligns(&doc), edited);
    let copy = doc.save().unwrap().path;
    assert_eq!(aligns(&ThemeDocument::open(&copy).unwrap()), edited);
}
