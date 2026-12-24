//! The import of the Vendor App's and JLD's Themes into our own library, over
//! made-up vendor folders (issue #60).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use aioscreen_theme::{Imported, Library};
use serde_json::{json, Value};

/// A folder under the system temp dir, removed on drop.
struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "aioscreen-import-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn vendor(&self) -> PathBuf {
        self.0.join("vendor")
    }

    fn jld(&self) -> PathBuf {
        self.0.join("jld")
    }

    fn library(&self) -> Library {
        Library::new(self.0.join("library"))
    }

    fn sources(&self) -> [PathBuf; 2] {
        [self.vendor(), self.jld()]
    }

    fn import(&self) -> Imported {
        let library = self.library();
        let plan = library.plan_import(&self.sources()).unwrap();
        library.import(plan).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn theme(id: &str, label: &str, media: &str) -> Value {
    json!({
        "id": id,
        "label": label,
        "deviceWidth": 480,
        "deviceHeight": 480,
        "bgMedia": [media],
        "bgConfig": {},
        "preView": format!("media\\image\\{id}.jpg"),
        "children": [],
    })
}

/// A vendor Theme file with its Background and card picture.
fn put_theme(root: &Path, file: &str, value: &Value, media: &[u8]) {
    put(
        root,
        &format!("themes/{file}"),
        serde_json::to_string(value).unwrap().as_bytes(),
    );
    put(root, value["bgMedia"][0].as_str().unwrap(), media);
    let preview = value["preView"].as_str().unwrap().replace('\\', "/");
    put(root, &preview, b"card");
}

/// Every file under `root`: its bytes and when it was written.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let time = fs::metadata(&path).unwrap().modified().unwrap();
                found.insert(path.clone(), (fs::read(&path).unwrap(), time));
            }
        }
    }
    found
}

fn background(library: &Library, id: &str) -> Vec<u8> {
    let themes = library.themes().unwrap();
    let theme = themes.iter().find(|t| t.id == id).unwrap();
    let media = theme.background.media.as_ref().unwrap();
    fs::read(library.media_path(&media.path)).unwrap()
}

fn ids(library: &Library) -> Vec<String> {
    let mut ids: Vec<String> = library
        .themes()
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn both_libraries_come_across_and_the_originals_are_untouched() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/one.mp4"),
        b"one",
    );
    put_theme(
        &sandbox.jld(),
        "2_b.json",
        &theme("200_bbbb", "Two", "media/video/two.mp4"),
        b"two",
    );
    put(&sandbox.vendor(), "media/video/unused.mp4", b"unused");
    let before = (snapshot(&sandbox.vendor()), snapshot(&sandbox.jld()));

    let done = sandbox.import();

    assert_eq!((done.themes, done.files), (2, 4));
    assert!(done.problems.is_empty(), "{:?}", done.problems);
    let library = sandbox.library();
    assert_eq!(ids(&library), ["100_aaaa", "200_bbbb"]);
    assert_eq!(background(&library, "100_aaaa"), b"one");
    assert_eq!(background(&library, "200_bbbb"), b"two");
    assert!(!library.root().join("media/video/unused.mp4").exists());
    assert_eq!(
        (snapshot(&sandbox.vendor()), snapshot(&sandbox.jld())),
        before
    );
    // The player reads only the library.
    fs::remove_dir_all(sandbox.vendor()).unwrap();
    fs::remove_dir_all(sandbox.jld()).unwrap();
    assert_eq!(background(&library, "200_bbbb"), b"two");
    let card = library.themes().unwrap()[0].preview.clone().unwrap();
    assert!(library.media_path(&card).is_file());
}

#[test]
fn a_second_run_adds_only_what_is_new() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/one.mp4"),
        b"one",
    );
    put_theme(
        &sandbox.vendor(),
        "2_b.json",
        &theme("200_bbbb", "Gone", "media/video/two.mp4"),
        b"two",
    );
    sandbox.import();
    let library = sandbox.library();
    // The user deleted one Theme from the library: it stays deleted.
    fs::remove_file(library.root().join("themes/2_b.json")).unwrap();
    let before = snapshot(&library.root().join("themes"));
    let again = sandbox.import();
    assert_eq!((again.themes, again.files), (0, 0));
    assert_eq!(snapshot(&library.root().join("themes")), before);

    put_theme(
        &sandbox.jld(),
        "3_c.json",
        &theme("300_cccc", "Three", "media/video/three.mp4"),
        b"three",
    );
    let later = sandbox.import();
    assert_eq!(later.themes, 1);
    assert_eq!(ids(&library), ["100_aaaa", "300_cccc"]);
}

#[test]
fn two_themes_with_one_file_name_and_different_content_both_survive() {
    let sandbox = Sandbox::new();
    // The same file, id and media names, but different Themes.
    put_theme(
        &sandbox.vendor(),
        "1_same.json",
        &theme("100_aaaa", "Mine", "media/video/bg.mp4"),
        b"from the Vendor App",
    );
    let other = theme("100_aaaa", "Theirs", "media/video/bg.mp4");
    put_theme(&sandbox.jld(), "1_same.json", &other, b"from JLD");

    let library = sandbox.library();
    let plan = library.plan_import(&sandbox.sources()).unwrap();
    let from_jld = plan.id_of(1, "100_aaaa").unwrap().to_owned();
    assert_eq!(plan.id_of(0, "100_aaaa"), Some("100_aaaa"));
    library.import(plan).unwrap();

    assert_ne!(from_jld, "100_aaaa");
    assert_eq!(ids(&library), ["100_aaaa".to_owned(), from_jld.clone()]);
    assert_eq!(background(&library, "100_aaaa"), b"from the Vendor App");
    assert_eq!(background(&library, &from_jld), b"from JLD");

    // A later run still knows which is which, and adds nothing.
    let again = library.plan_import(&sandbox.sources()).unwrap();
    assert_eq!(again.id_of(1, "100_aaaa"), Some(from_jld.as_str()));
    assert_eq!(library.import(again).unwrap().themes, 0);
}

#[test]
fn a_theme_in_both_vendor_folders_and_shared_media_are_copied_once() {
    let sandbox = Sandbox::new();
    let both = theme("100_aaaa", "Both", "media/video/bg.mp4");
    put_theme(&sandbox.vendor(), "1_a.json", &both, b"same bytes");
    put_theme(&sandbox.jld(), "1_a.json", &both, b"same bytes");
    put_theme(
        &sandbox.jld(),
        "2_b.json",
        &theme("200_bbbb", "Renamed media", "media/video/other-name.mp4"),
        b"same bytes",
    );

    let library = sandbox.library();
    let plan = library.plan_import(&sandbox.sources()).unwrap();
    // One video, two card pictures, two Theme files.
    let themes: u64 = plan.theme_bytes();
    assert_eq!(plan.bytes_needed(), 10 + 2 * 4 + themes);
    let done = library.import(plan).unwrap();

    assert_eq!((done.themes, done.files), (2, 3));
    assert_eq!(background(&library, "200_bbbb"), b"same bytes");
    assert!(!library.root().join("media/video/other-name.mp4").exists());
}

#[test]
fn a_missing_or_half_written_vendor_file_is_reported_and_the_rest_comes_across() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "Good", "media/video/good.mp4"),
        b"good",
    );
    put(&sandbox.vendor(), "themes/2_b.json", b"{\"id\": \"200_bb");
    let lost = theme("300_cccc", "Lost", "media/video/lost.mp4");
    put_theme(&sandbox.vendor(), "3_c.json", &lost, b"lost");
    fs::remove_file(sandbox.vendor().join("media/video/lost.mp4")).unwrap();
    let uncarded = theme("400_dddd", "No card", "media/video/card.mp4");
    put_theme(&sandbox.vendor(), "4_d.json", &uncarded, b"video");
    fs::remove_file(sandbox.vendor().join("media/image/400_dddd.jpg")).unwrap();

    let done = sandbox.import();

    assert_eq!(ids(&sandbox.library()), ["100_aaaa", "400_dddd"]);
    let problems = done.problems.join("\n");
    for name in ["2_b.json", "lost.mp4", "400_dddd.jpg"] {
        assert!(problems.contains(name), "{name} not in {problems}");
    }

    // The vendor file is back: the next run picks the Theme up.
    put(&sandbox.vendor(), "media/video/lost.mp4", b"lost");
    assert_eq!(sandbox.import().themes, 1);
    assert_eq!(background(&sandbox.library(), "300_cccc"), b"lost");
}

#[test]
fn a_failed_write_keeps_what_works_and_the_next_run_finishes() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/one.mp4"),
        b"one",
    );
    put_theme(
        &sandbox.vendor(),
        "2_b.json",
        &theme("200_bbbb", "Two", "media/video/two.mp4"),
        b"two",
    );
    let library = sandbox.library();
    // A folder where the second Theme's temporary file goes, as a write that
    // fails part way.
    let blocked = library.root().join("media/video/two.mp4.importing");
    fs::create_dir_all(&blocked).unwrap();

    let plan = library.plan_import(&sandbox.sources()).unwrap();
    let why = library.import(plan).unwrap_err().to_string();
    assert!(why.contains("two.mp4"), "{why}");
    assert!(why.contains("run it again"), "{why}");
    assert_eq!(ids(&library), ["100_aaaa"]);
    assert!(!library.import_finished());

    fs::remove_dir(blocked).unwrap();
    // Half a copy left by an interrupted run.
    put(library.root(), "media/video/two.mp4.importing", b"t");
    assert_eq!(sandbox.import().themes, 1);
    assert_eq!(background(&library, "200_bbbb"), b"two");
    assert!(library.import_finished());
    assert!(!library
        .root()
        .join("media/video/two.mp4.importing")
        .exists());
}

#[test]
fn a_run_stopped_before_it_noted_a_theme_does_not_copy_it_again() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/one.mp4"),
        b"one",
    );
    sandbox.import();
    let library = sandbox.library();
    fs::remove_file(library.root().join("imported.json")).unwrap();

    let again = sandbox.import();

    assert_eq!((again.themes, again.files), (0, 0));
    assert_eq!(ids(&library), ["100_aaaa"]);
}

#[test]
fn a_media_path_outside_the_vendor_folder_is_refused() {
    let sandbox = Sandbox::new();
    put(&sandbox.0, "secret.txt", b"secret");
    let mut outside = theme("100_aaaa", "Outside", "media/video/one.mp4");
    put_theme(&sandbox.vendor(), "1_a.json", &outside, b"one");
    outside["bgMedia"] = json!(["media/../../secret.txt"]);
    put(
        &sandbox.vendor(),
        "themes/1_a.json",
        outside.to_string().as_bytes(),
    );

    let done = sandbox.import();

    assert_eq!(done.themes, 0);
    assert!(done.problems.join("\n").contains("secret.txt"));
}

/// A junction needs no administrator to make, and the tray app that follows
/// it is one.
#[cfg(windows)]
#[test]
fn a_media_folder_linked_from_elsewhere_is_refused() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_480_480_A_a.json",
        &theme("a", "A", "media/linked/secret.jpg"),
        b"",
    );
    let linked = sandbox.vendor().join("media").join("linked");
    fs::remove_dir_all(&linked).unwrap();
    put(&sandbox.0, "elsewhere/secret.jpg", b"secret");
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([&linked, &sandbox.0.join("elsewhere")])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    assert_eq!(fs::read(linked.join("secret.jpg")).unwrap(), b"secret");

    let done = sandbox.import();

    assert_eq!(done.themes, 0);
    assert_eq!(done.problems.len(), 1, "{:?}", done.problems);
    let library = sandbox.library();
    assert!(!library.media_path("media/linked/secret.jpg").exists());
}

#[test]
fn a_library_inside_a_vendor_folder_is_refused() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/one.mp4"),
        b"one",
    );
    let inside = Library::new(sandbox.vendor().join("library"));
    assert!(inside.plan_import(&sandbox.sources()).is_err());
}

/// The tray app imports as administrator, so only what a Theme can show is
/// copied, whatever a vendor file asks for.
#[test]
fn a_reference_that_is_no_picture_or_video_is_not_copied() {
    let sandbox = Sandbox::new();
    put_theme(
        &sandbox.vendor(),
        "1_a.json",
        &theme("100_aaaa", "One", "media/video/evil.dll"),
        b"MZ",
    );

    let done = sandbox.import();

    assert_eq!(done.themes, 0);
    assert!(!sandbox
        .library()
        .root()
        .join("media/video/evil.dll")
        .exists());
    assert!(done.problems.join("\n").contains("evil.dll"));
}
