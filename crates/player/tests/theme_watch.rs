//! The Theme watcher over a real folder: which writes count as a change.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use aioscreen_player::ThemeWatch;
use aioscreen_theme::Library;

/// A library folder under the system temp dir, removed on drop.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("aioscreen-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("themes")).unwrap();
        Self(root)
    }

    fn themes(&self) -> PathBuf {
        self.0.join("themes")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts a watch that counts its wake calls.
fn watch(folder: &Folder) -> (ThemeWatch, Arc<AtomicU32>) {
    let wakes = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&wakes);
    let watch = ThemeWatch::start(&Library::new(folder.0.clone()), move || {
        counted.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap();
    (watch, wakes)
}

/// Whether the watch reports a change within `within`.
fn changes_within(watch: &ThemeWatch, within: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < within {
        if watch.take() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn quiet() -> Duration {
    ThemeWatch::SETTLE * 3
}

#[test]
fn a_temporary_file_is_not_a_change() {
    let folder = Folder::new("temp");
    let (watch, wakes) = watch(&folder);
    let temp = folder.themes().join(".1_2400_1080_A.json.42-0.tmp");
    std::fs::write(&temp, "{").unwrap();
    std::fs::remove_file(&temp).unwrap();
    std::fs::write(folder.themes().join("notes.txt"), "hi").unwrap();
    assert!(!changes_within(&watch, quiet()));
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
}

#[test]
fn a_burst_of_writes_is_one_change() {
    let folder = Folder::new("burst");
    let (watch, wakes) = watch(&folder);
    let theme = folder.themes().join("1_2400_1080_A.json");
    for n in 0..5 {
        std::fs::write(&theme, format!("{{\"n\": {n}}}")).unwrap();
        std::thread::sleep(ThemeWatch::SETTLE / 5);
    }
    assert!(changes_within(&watch, quiet()));
    assert!(!changes_within(&watch, quiet()), "one burst, one change");
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}

#[test]
fn renaming_a_temporary_file_onto_a_theme_is_a_change() {
    let folder = Folder::new("rename");
    let (watch, _) = watch(&folder);
    let temp = folder.themes().join(".1_2400_1080_A.json.42-0.tmp");
    std::fs::write(&temp, "{}").unwrap();
    std::fs::rename(&temp, folder.themes().join("1_2400_1080_A.json")).unwrap();
    assert!(changes_within(&watch, quiet()));
}

#[test]
fn deleting_a_theme_is_a_change() {
    let folder = Folder::new("delete");
    let theme = folder.themes().join("1_2400_1080_A.json");
    std::fs::write(&theme, "{}").unwrap();
    let (watch, _) = watch(&folder);
    std::fs::remove_file(&theme).unwrap();
    assert!(changes_within(&watch, quiet()));
}

fn age(path: &Path, by: Duration) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - by).unwrap();
}

#[test]
fn starting_clears_only_stale_temporary_files() {
    let folder = Folder::new("stale");
    let stale = folder.themes().join(".1_2400_1080_A.json.42-0.tmp");
    let fresh = folder.themes().join(".1_2400_1080_A.json.43-0.tmp");
    let theme = folder.themes().join("1_2400_1080_A.json");
    for path in [&stale, &fresh, &theme] {
        std::fs::write(path, "{}").unwrap();
    }
    age(&stale, Duration::from_secs(3600));
    age(&theme, Duration::from_secs(3600));
    let _watch = watch(&folder);
    assert!(!stale.exists(), "a save that died long ago is cleared");
    assert!(fresh.exists(), "a save in progress is left alone");
    assert!(theme.exists());
}
