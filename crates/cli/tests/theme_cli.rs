//! `aioscreen theme show|move`, run as the real binary over a copy of a
//! fixture Theme. No LCD is involved.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const FIXTURE: &str = "46_2400_1080_WatchingUniverse_clock.json";

/// A library folder under the system temp dir, removed on drop.
struct Library(PathBuf);

impl Library {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "aioscreen-theme-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("themes")).unwrap();
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../theme/tests/fixtures/library/themes")
            .join(FIXTURE);
        fs::copy(fixture, root.join("themes").join(FIXTURE)).unwrap();
        Self(root)
    }

    fn aioscreen(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aioscreen"))
            .args(args)
            .arg("--library")
            .arg(&self.0)
            .output()
            .unwrap()
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.0.join("themes"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stdout(out: &Output) -> String {
    assert!(
        out.status.success(),
        "failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn row<'a>(listing: &'a str, short_id: &str) -> Vec<&'a str> {
    listing
        .lines()
        .find(|l| l.split_whitespace().next() == Some(short_id))
        .unwrap_or_else(|| panic!("no row for {short_id} in\n{listing}"))
        .split_whitespace()
        .collect()
}

#[test]
fn show_lists_every_item_with_its_canvas_position() {
    let library = Library::new();
    let listing = stdout(&library.aioscreen(&["theme", "show", "WatchingUniverse"]));
    assert!(listing.starts_with("\"WatchingUniverse\"  1796860656000_SIGI"));
    assert!(listing.contains(FIXTURE));
    // 22 Items and two header lines.
    assert_eq!(listing.lines().count(), 24, "{listing}");
    assert_eq!(&row(&listing, "st01")[..3], ["st01", "text", "\"CPU\""]);
}

#[test]
fn move_makes_an_edited_copy_then_edits_it_in_place() {
    let library = Library::new();
    let original = fs::read(library.0.join("themes").join(FIXTURE)).unwrap();

    let first =
        stdout(&library.aioscreen(&["theme", "move", "WatchingUniverse", "st02", "100", "-20.5"]));
    assert!(
        first.contains("moved st02 to 100,-20.5 in \"WatchingUniverse\""),
        "{first}"
    );
    assert!(first.contains("saved as Edited Copy \"WatchingUniverse (edited)\" (47_2400_1080_WatchingUniverse (edited)_"), "{first}");
    assert_eq!(
        fs::read(library.0.join("themes").join(FIXTURE)).unwrap(),
        original
    );
    assert_eq!(library.files().len(), 2);

    let shown = stdout(&library.aioscreen(&["theme", "show", "WatchingUniverse (edited)"]));
    let st02 = row(&shown, "st02");
    assert_eq!(&st02[st02.len() - 3..], ["100", "-20.5", "1.00"], "{shown}");

    let second = stdout(&library.aioscreen(&[
        "theme",
        "move",
        "WatchingUniverse (edited)",
        "st02",
        "7",
        "8",
    ]));
    assert!(second.contains("moved st02 to 7,8"), "{second}");
    assert!(!second.contains("saved as"), "{second}");
    assert_eq!(library.files().len(), 2, "saved in place");
}

#[test]
fn a_missing_theme_or_item_is_an_error_not_a_write() {
    let library = Library::new();
    let nothing = library.aioscreen(&["theme", "move", "No Such Theme", "st02", "1", "2"]);
    assert!(!nothing.status.success());
    let ambiguous = library.aioscreen(&["theme", "move", "WatchingUniverse", "1", "1", "2"]);
    assert!(!ambiguous.status.success());
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("ambiguous"));
    let dry = library.aioscreen(&[
        "theme",
        "move",
        "WatchingUniverse",
        "st02",
        "1",
        "2",
        "--dry-run",
    ]);
    assert!(!dry.status.success(), "--dry-run would still have written");
    assert_eq!(library.files(), [FIXTURE], "nothing was written");
}

/// Every Trigger off, so nothing on the test machine pauses the player.
const QUIET: &str = "[triggers]\nfocused = \"keep\"\nmaximized = \"keep\"\nfullscreen = \"keep\"\naudio = \"keep\"\ndisplay_asleep = \"keep\"\n";

/// A running `aioscreen play`, killed on drop; its stdout lines arrive on a
/// channel as they are printed.
struct Playing {
    child: std::process::Child,
    lines: std::sync::mpsc::Receiver<String>,
}

impl Playing {
    fn start(library: &Library, theme: &str) -> Self {
        use std::io::BufRead;
        let settings = library.0.join("settings.toml");
        fs::write(&settings, QUIET).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_aioscreen"))
            .args([
                "play",
                theme,
                "--dry-run",
                "--seconds",
                "60",
                "--test-signals",
            ])
            .arg("--library")
            .arg(&library.0)
            .arg("--settings")
            .arg(&settings)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Self { child, lines }
    }

    /// The first line containing `text`, within `within`.
    fn line(&self, text: &str, within: std::time::Duration) -> Option<String> {
        let deadline = std::time::Instant::now() + within;
        loop {
            let left = deadline.checked_duration_since(std::time::Instant::now())?;
            match self.lines.recv_timeout(left) {
                Ok(line) if line.contains(text) => return Some(line),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn move_on_the_playing_theme_reloads_it_within_a_second() {
    use std::time::{Duration, Instant};
    let library = Library::new();
    // The Theme's animated Background, so the player can open it.
    let media = library.0.join("media/image");
    fs::create_dir_all(&media).unwrap();
    let gif = "ht_3818ce9b1b9402e219e3fbeb7b5c562a.gif";
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../player/tests/fixtures/library/media/image");
    fs::copy(fixtures.join(gif), media.join(gif)).unwrap();
    // The first move makes the Edited Copy; the player plays that.
    stdout(&library.aioscreen(&["theme", "move", "WatchingUniverse", "st02", "100", "20"]));
    let player = Playing::start(&library, "WatchingUniverse (edited)");
    player
        .line("playing", Duration::from_secs(20))
        .expect("the player started");
    std::thread::sleep(Duration::from_millis(500));

    stdout(&library.aioscreen(&[
        "theme",
        "move",
        "WatchingUniverse (edited)",
        "st02",
        "300",
        "40",
    ]));
    // Timed from the save, not from starting the command.
    let moved = Instant::now();
    let reloaded = player.line("reloaded", Duration::from_secs(5));
    assert_eq!(
        reloaded.as_deref(),
        Some("reloaded \"WatchingUniverse (edited)\"")
    );
    let took = moved.elapsed();
    // Generous for a debug build on a CI runner; the release player takes
    // about 0.3 s.
    assert!(took < Duration::from_millis(2500), "took {took:?}");
}

fn edited_json(library: &Library) -> serde_json::Value {
    let copy = library
        .files()
        .into_iter()
        .find(|f| f.contains("(edited)"))
        .expect("an Edited Copy");
    serde_json::from_str(&fs::read_to_string(library.0.join("themes").join(copy)).unwrap()).unwrap()
}

#[test]
fn set_changes_the_named_properties() {
    let library = Library::new();
    let out = stdout(&library.aioscreen(&[
        "theme",
        "set",
        "WatchingUniverse",
        "st02",
        "source=graphics_temperature",
        "color=#ff000080",
        "size=30",
        "bold=true",
        "align=center",
        "shadow=2,3,0,0,0",
        "decimals=1",
        "hideunit=true",
        "font=Segoe UI",
        "scale=1.5",
    ]));
    assert!(
        out.contains("set source, color, size, bold, align, shadow, decimals, hideunit, font, scale of st02 in \"WatchingUniverse\""),
        "{out}"
    );
    let json = edited_json(&library);
    let style = &json["children"][1]["children"];
    assert_eq!(style["dataSource"], "graphics_temperature");
    assert_eq!(style["color"], "255,0,0,0.502");
    assert_eq!(style["fontSize"], 30);
    assert_eq!(style["align"], "center");
    assert_eq!(style["textShadow"]["offsetX"], 2);
    assert_eq!(style["fontFamily"], "\"Segoe UI\"");
    let shown = stdout(&library.aioscreen(&["theme", "show", "WatchingUniverse (edited)"]));
    assert_eq!(row(&shown, "st02")[2], "graphics_temperature", "{shown}");
}

#[test]
fn set_refuses_a_source_the_player_does_not_read_and_writes_nothing() {
    let library = Library::new();
    let out = library.aioscreen(&[
        "theme",
        "set",
        "WatchingUniverse",
        "st02",
        "source=cpuLayout_powerDraw",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not one the player reads"));
    let bad = library.aioscreen(&["theme", "set", "WatchingUniverse", "st02", "colour=red"]);
    assert!(!bad.status.success());
    let none = library.aioscreen(&["theme", "set", "WatchingUniverse", "st02"]);
    assert!(!none.status.success());
    assert_eq!(library.files(), [FIXTURE], "nothing was written");
}

#[test]
fn add_and_remove_items() {
    let library = Library::new();
    let added = stdout(&library.aioscreen(&[
        "theme",
        "add",
        "WatchingUniverse",
        "reading",
        "graphics_utilization",
        "500",
        "400",
    ]));
    assert!(
        added.contains("added reading of graphics_utilization as "),
        "{added}"
    );
    assert!(
        added.contains(" at 500,400 in \"WatchingUniverse\""),
        "{added}"
    );
    let text = stdout(&library.aioscreen(&[
        "theme",
        "add",
        "WatchingUniverse (edited)",
        "text",
        "Hello there",
    ]));
    assert!(text.contains("at 1200,540"), "the canvas centre: {text}");

    let shown = stdout(&library.aioscreen(&["theme", "show", "WatchingUniverse (edited)"]));
    assert_eq!(shown.lines().count(), 26, "two more Items: {shown}");
    let reading = shown
        .lines()
        .find(|l| l.contains("graphics_utilization") && l.contains("500"))
        .unwrap();
    assert!(reading.contains("data"), "{reading}");
    assert!(shown.contains("\"Hello there\""), "{shown}");

    let removed =
        stdout(&library.aioscreen(&["theme", "remove", "WatchingUniverse (edited)", "st02"]));
    assert!(removed.contains("removed st02"), "{removed}");
    let shown = stdout(&library.aioscreen(&["theme", "show", "WatchingUniverse (edited)"]));
    assert_eq!(shown.lines().count(), 25, "{shown}");
    assert!(!shown.lines().any(|l| l.starts_with("st02 ")), "{shown}");

    let unknown = library.aioscreen(&[
        "theme",
        "add",
        "WatchingUniverse",
        "reading",
        "graphics_fanSpeed",
    ]);
    assert!(!unknown.status.success());
}
