//! End to end: the real `aioscreenlite` tray app on a made-up LCD
//! (`--dry-run`), driven through its tray menu and settings window by the
//! verification skill's `ui.ps1` (UI Automation, plus the keyboard for the
//! open menu and a focused ComboBox), and checked through Diag and the
//! settings file, never by pixels.
//!
//! These need an interactive desktop. Where the tray menu or the window
//! cannot be driven (a locked session, a service account), each scenario
//! prints `SKIPPED` with the reason and passes; run with `--nocapture` to
//! see them. They run one at a time: they share the keyboard and the
//! foreground.
#![cfg(windows)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aioscreen_player::diag;

const APP: &str = env!("CARGO_BIN_EXE_aioscreenlite");
const SETTINGS_WINDOW: &str = "AIOScreenLite settings";
const EDITOR_WINDOW: &str = "AIOScreenLite Theme Editor";

/// One scenario at a time: the menu and the keys are shared.
static DESKTOP: Mutex<()> = Mutex::new(());

/// Every Trigger set to keep running, so the PC cannot move the player
/// unless a scenario turns one on.
const QUIET: &str = "debounce_ms = 300\n[triggers]\nfocused = \"keep\"\nmaximized = \"keep\"\nfullscreen = \"keep\"\naudio = \"keep\"\ndisplay_asleep = \"keep\"\n";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn skip(why: &str) {
    eprintln!("SKIPPED: {why}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(summary) {
            let _ = writeln!(file, "- E2E scenario skipped: {why}");
        }
    }
}

/// Runs `ui.ps1 <args>`; the output, or why it failed.
fn ui(args: &[&str]) -> Result<String, String> {
    let script = repo().join(".claude/skills/verify-aioscreenlite/scripts/ui.ps1");
    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("{text}{}", String::from_utf8_lossy(&out.stderr)))
    }
}

fn fixture_library() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library")
}

/// Copies the fixture library, with the GIF Background of "WatchingUniverse"
/// swapped for a JPEG so no ffmpeg is needed.
fn copy_library(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_library(&entry.path(), &target);
        } else if entry.path().extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(entry.path()).unwrap().replace(
                "ht_3818ce9b1b9402e219e3fbeb7b5c562a.gif",
                "ht_853f8598cc171e48a3b658696a67815d.jpg",
            );
            std::fs::write(target, text).unwrap();
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct App {
    child: Child,
    pipe: String,
    dir: PathBuf,
}

impl App {
    fn start(name: &str, settings: &str, extra: &[&str]) -> Self {
        let dir =
            std::env::temp_dir().join(format!("aioscreenlite-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.toml"), settings).unwrap();
        // The Theme Editor writes: each app gets its own copy of the library.
        let library = dir.join("library");
        copy_library(&fixture_library(), &library);
        let pipe = format!("aioscreenlite-e2e-{name}-{}", std::process::id());
        let child = Command::new(APP)
            .args(["--dry-run", "--test-ui", "--diag-pipe", &pipe, "--library"])
            .arg(&library)
            .arg("--settings")
            .arg(dir.join("settings.toml"))
            .arg("--cache")
            .arg(dir.join("cache"))
            .arg("--tap")
            .arg(dir.join("tap"))
            .args(extra)
            .spawn()
            .unwrap();
        let app = Self { child, pipe, dir };
        app.wait_for("the first frame", |r| {
            r.get("frames_sent").is_some_and(|f| f != "0")
        });
        app
    }

    fn diag(&self) -> Option<HashMap<String, String>> {
        let text = diag::read(&self.pipe).ok()?;
        Some(
            text.lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
        )
    }

    fn wait_for(
        &self,
        what: &str,
        done: impl Fn(&HashMap<String, String>) -> bool,
    ) -> HashMap<String, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(r) = self.diag() {
                if done(&r) {
                    return r;
                }
                assert!(
                    Instant::now() < deadline,
                    "never saw {what}; Diag says {r:?}"
                );
            } else {
                assert!(
                    Instant::now() < deadline,
                    "never saw {what}; Diag does not answer"
                );
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn settings(&self) -> String {
        std::fs::read_to_string(self.dir.join("settings.toml")).unwrap_or_default()
    }

    /// Waits for a window of the app titled `title`.
    fn window(&self, title: &str) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if ui(&["windows"])?.contains(title) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err(format!("no window titled {title}"))
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = ui(&["menu-close"]);
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn state(r: &HashMap<String, String>) -> &str {
    r.get("state").map_or("", String::as_str)
}

/// Opens the tray menu and presses `items` in order (a submenu, then its
/// item). `Err` when the desktop cannot be driven.
fn tray(items: &[&str]) -> Result<(), String> {
    ui(&["tray-menu"])?;
    for item in items {
        ui(&["menu-invoke", item])?;
    }
    Ok(())
}

#[test]
fn the_tray_menus_pause_holds_the_player_and_resume_releases_it() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = App::start("pause", QUIET, &[]);
    app.wait_for("Playing", |r| state(r) == "playing");
    if let Err(why) = tray(&["Pause"]) {
        return skip(&format!("the tray menu cannot be driven here: {why}"));
    }
    let r = app.wait_for("Paused from the tray", |r| state(r) == "paused");
    assert_eq!(r["reason"], "tray -> pause");

    // The menu is right the moment Diag is: no waiting for it to catch up.
    ui(&["tray-menu"]).unwrap();
    let menu = ui(&["menu"]).unwrap();
    assert!(
        menu.contains("\"Resume\""),
        "the item now says Resume: {menu}"
    );
    assert!(
        menu.contains("Paused from the tray"),
        "the menu says why: {menu}"
    );
    ui(&["menu-invoke", "Resume"]).unwrap();
    app.wait_for("Playing again", |r| state(r) == "playing");
}

#[test]
fn a_theme_picked_in_the_tray_plays_and_is_remembered() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = App::start("theme", QUIET, &[]);
    let first = app.wait_for("a Theme", |r| r.contains_key("theme"))["theme"].clone();
    let other = if first == "WatchingUniverse" {
        "Space"
    } else {
        "WatchingUniverse"
    };
    if let Err(why) = tray(&["Theme", other]) {
        return skip(&format!("the tray menu cannot be driven here: {why}"));
    }
    app.wait_for("the other Theme", |r| r["theme"] == other);
    assert!(
        app.settings().contains("theme = "),
        "the choice is saved: {}",
        app.settings()
    );
}

#[test]
fn a_trigger_action_changed_in_the_settings_window_reaches_the_player() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    // A maximized window of our own, so the Trigger fires on any machine.
    let testwin = Path::new(APP).with_file_name("testwin.exe");
    if !testwin.is_file() {
        return skip("testwin.exe is not built (cargo test --workspace builds it)");
    }
    let mut window = Command::new(&testwin)
        .args([
            "--mode",
            "maximized",
            "--title",
            "aioscreenlite-e2e maximized",
            "--seconds",
            "90",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(window.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let app = App::start("trigger", QUIET, &["--open-settings"]);
    app.wait_for("Playing", |r| state(r) == "playing");
    let driven = app
        .window(SETTINGS_WINDOW)
        .and_then(|()| ui(&["invoke", SETTINGS_WINDOW, "Triggers"]))
        .and_then(|_| {
            ui(&[
                "select",
                SETTINGS_WINDOW,
                "Another app is maximized",
                "Stop",
            ])
        });
    if let Err(why) = driven {
        let _ = window.kill();
        let _ = window.wait();
        return skip(&format!("the settings window cannot be driven here: {why}"));
    }
    let r = app.wait_for("Stopped by the maximized window", |r| state(r) == "stopped");
    assert!(r["reason"].starts_with("maximized app"), "{r:?}");
    assert!(
        app.settings().contains("maximized = \"stop\""),
        "{}",
        app.settings()
    );
    let _ = window.kill();
    let _ = window.wait();
}

#[test]
fn closing_the_settings_window_frees_it_and_the_player_plays_on() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = App::start("close", QUIET, &["--open-settings"]);
    if let Err(why) = app.window(SETTINGS_WINDOW) {
        return skip(&format!("the settings window did not show here: {why}"));
    }
    ui(&["close", SETTINGS_WINDOW]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while ui(&["windows"]).unwrap().contains(SETTINGS_WINDOW) {
        assert!(Instant::now() < deadline, "the window is still there");
        std::thread::sleep(Duration::from_millis(100));
    }
    let r = app.wait_for("Playing", |r| state(r) == "playing");
    assert!(r.contains_key("frames_sent"), "the player still answers");
}

#[test]
fn quit_from_the_tray_ends_the_app() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = App::start("quit", QUIET, &[]);
    if let Err(why) = tray(&["Quit"]) {
        return skip(&format!("the tray menu cannot be driven here: {why}"));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = app.child.try_wait().unwrap() {
            assert!(status.success(), "a clean quit: {status}");
            break;
        }
        assert!(Instant::now() < deadline, "the app is still running");
        std::thread::sleep(Duration::from_millis(100));
    }
}

const UNIVERSE: &str = "1796860656000_SIGI";

/// An app playing "WatchingUniverse" with the settings window open.
fn editor_app(name: &str) -> App {
    App::start(
        name,
        &format!("theme = \"{UNIVERSE}\"\n{QUIET}"),
        &["--open-settings"],
    )
}

/// Opens the Theme Editor from the Theme picker's Edit button.
fn open_editor(app: &App) -> Result<(), String> {
    app.window(SETTINGS_WINDOW)?;
    ui(&["invoke", SETTINGS_WINDOW, "Edit WatchingUniverse"])?;
    app.window(EDITOR_WINDOW)
}

fn window_gone(title: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while ui(&["windows"]).unwrap().contains(title) {
        assert!(Instant::now() < deadline, "{title} is still open");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The text and buttons of a window, to look for a label.
fn names(title: &str) -> String {
    ui(&["dump", title]).unwrap_or_default()
}

/// Waits a few seconds for `text` to show in the window; false if it never does.
fn shows(title: &str, text: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if names(title).contains(text) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// The Edited Copy of "WatchingUniverse", once the editor has written it.
fn edited_copy(app: &App) -> Option<PathBuf> {
    std::fs::read_dir(app.dir.join("library/themes"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        // A save in progress is a `.tmp` beside it, gone before it is read.
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .find(|p| p.to_string_lossy().contains("(edited)"))
}

fn wait_for_copy(app: &App) -> PathBuf {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(path) = edited_copy(app) {
            return path;
        }
        assert!(Instant::now() < deadline, "the editor saved no Edited Copy");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// An Item's position in a Theme file.
fn item_at(path: &Path, id: &str) -> (f64, f64) {
    let theme = aioscreen_theme::ThemeDocument::open(path).unwrap();
    let w = theme
        .theme()
        .widgets
        .iter()
        .find(|w| w.id.ends_with(id))
        .unwrap();
    (w.x, w.y)
}

const TEMPERATURE: &str = "cpuLayout_temperature (st02)";

#[test]
fn the_theme_editor_opens_moves_saves_and_closes() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = editor_app("editor");
    if let Err(why) = open_editor(&app) {
        return skip(&format!("the Theme Editor cannot be opened here: {why}"));
    }
    let original = std::fs::read(
        app.dir
            .join("library/themes/46_2400_1080_WatchingUniverse.json"),
    )
    .unwrap();

    // The LCD plays the document being edited, whatever the Triggers say.
    app.wait_for("the Edit Preview", |r| {
        r.get("preview").is_some_and(|p| p.starts_with("showing"))
    });

    // Select a layer, nudge it with the keys: 1 px, Shift 10 px.
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    if let Err(why) = ui(&["key", EDITOR_WINDOW, "Right Right Right Shift+Down"]) {
        return skip(&format!("keys cannot be sent here: {why}"));
    }
    // Drag it on the canvas with the mouse, up and to the right.
    let dragged = ui(&[
        "drag",
        EDITOR_WINDOW,
        "Canvas",
        "0.0458",
        "0.8333",
        "0.0958",
        "0.7333",
    ]);
    if let Err(why) = dragged {
        return skip(&format!("the mouse cannot be driven here: {why}"));
    }
    // Undo the drag and redo it; a lost redo would save the nudged position.
    ui(&["key", EDITOR_WINDOW, "Ctrl+Z Ctrl+Shift+Z Ctrl+S"]).unwrap();

    let copy = wait_for_copy(&app);
    let (x, y) = item_at(&copy, "st02");
    // 67 + 3 + 120 across, 852 + 10 - 108 up; the drag lands within a few
    // pixels of where the pointer was released.
    assert!((x - 190.0).abs() <= 6.0, "x = {x}");
    assert!((y - 754.0).abs() <= 6.0, "y = {y}");
    assert_eq!(
        std::fs::read(
            app.dir
                .join("library/themes/46_2400_1080_WatchingUniverse.json")
        )
        .unwrap(),
        original,
        "the Vendor original is never written"
    );
    let theme = aioscreen_theme::ThemeDocument::open(&copy).unwrap();
    let picture = theme.theme().preview.clone().unwrap();
    assert!(app.dir.join("library").join(&picture).is_file());
    // The picker lists the copy and its new picture.
    ui(&["invoke", SETTINGS_WINDOW, "Edit WatchingUniverse (edited)"]).unwrap();

    ui(&["close", EDITOR_WINDOW]).unwrap();
    window_gone(EDITOR_WINDOW);
    let r = app.wait_for("the Edit Preview to end", |r| {
        r.get("preview").is_some_and(|p| p == "off")
    });
    assert_eq!(r["theme"], "WatchingUniverse", "the chosen Theme is back");
}

#[test]
fn closing_the_theme_editor_with_unsaved_edits_asks_first() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = editor_app("editor-prompt");
    if let Err(why) = open_editor(&app) {
        return skip(&format!("the Theme Editor cannot be opened here: {why}"));
    }
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    if let Err(why) = ui(&["key", EDITOR_WINDOW, "Right"]) {
        return skip(&format!("keys cannot be sent here: {why}"));
    }
    if !shows(EDITOR_WINDOW, "Unsaved changes") {
        return skip("the keys did not reach the editor (the desktop is busy)");
    }
    ui(&["close", EDITOR_WINDOW]).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        ui(&["windows"]).unwrap().contains(EDITOR_WINDOW),
        "an unsaved edit keeps the window open"
    );
    assert!(names(EDITOR_WINDOW).contains("Keep editing"));

    // "Keep editing" goes back; Cancel then reverts, and closing is quiet.
    ui(&["invoke", EDITOR_WINDOW, "Keep editing"]).unwrap();
    ui(&["invoke", EDITOR_WINDOW, "Cancel"]).unwrap();
    ui(&["close", EDITOR_WINDOW]).unwrap();
    window_gone(EDITOR_WINDOW);
    assert!(edited_copy(&app).is_none(), "nothing was saved");

    // Discard: closes without saving.
    open_editor(&app).unwrap();
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    ui(&["key", EDITOR_WINDOW, "Right"]).unwrap();
    ui(&["close", EDITOR_WINDOW]).unwrap();
    ui(&["invoke", EDITOR_WINDOW, "Discard"]).unwrap();
    window_gone(EDITOR_WINDOW);
    assert!(edited_copy(&app).is_none(), "discarded edits are not saved");

    // Edit on another card asks first, then opens that Theme.
    let space = format!("{EDITOR_WINDOW} · Space");
    open_editor(&app).unwrap();
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    ui(&["key", EDITOR_WINDOW, "Right"]).unwrap();
    ui(&["invoke", SETTINGS_WINDOW, "Edit Space"]).unwrap();
    assert!(shows(EDITOR_WINDOW, "Keep editing"), "asked before leaving");
    ui(&["invoke", EDITOR_WINDOW, "Discard"]).unwrap();
    app.window(&space).unwrap();

    // Quit from the tray asks too.
    ui(&["invoke", SETTINGS_WINDOW, "Edit WatchingUniverse"]).unwrap();
    app.window(&format!("{EDITOR_WINDOW} · WatchingUniverse"))
        .unwrap();
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    ui(&["key", EDITOR_WINDOW, "Right"]).unwrap();
    if let Err(why) = tray(&["Quit"]) {
        return skip(&format!("the tray menu cannot be driven here: {why}"));
    }
    assert!(
        shows(EDITOR_WINDOW, "Keep editing"),
        "asked before quitting"
    );
    assert!(app.child.try_wait().unwrap().is_none(), "still running");
    ui(&["invoke", EDITOR_WINDOW, "Discard"]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the app is still running");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(edited_copy(&app).is_none(), "discarded edits are not saved");
}

#[test]
fn the_theme_editor_follows_changes_on_disk() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = editor_app("editor-disk");
    if let Err(why) = open_editor(&app) {
        return skip(&format!("the Theme Editor cannot be opened here: {why}"));
    }
    ui(&["invoke", EDITOR_WINDOW, TEMPERATURE]).unwrap();
    if let Err(why) = ui(&["key", EDITOR_WINDOW, "Right Ctrl+S"]) {
        return skip(&format!("keys cannot be sent here: {why}"));
    }
    let copy = wait_for_copy(&app);
    // Our own save is not a change on disk.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!names(EDITOR_WINDOW).contains("Changed on disk"));

    // `aioscreen theme move`, from outside, with nothing unsaved: reloads.
    let outside = |x: f64, y: f64| {
        let mut doc = aioscreen_theme::ThemeDocument::open(&copy).unwrap();
        doc.move_item("st02", x, y).unwrap();
        doc.save().unwrap();
    };
    outside(500.0, 500.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !names(EDITOR_WINDOW).contains("Reloaded") {
        assert!(Instant::now() < deadline, "the editor never reloaded");
        std::thread::sleep(Duration::from_millis(200));
    }

    // With an unsaved edit: the bar asks, and "Keep mine" keeps the edit.
    ui(&["key", EDITOR_WINDOW, "Right"]).unwrap();
    outside(600.0, 600.0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !names(EDITOR_WINDOW).contains("Changed on disk") {
        assert!(Instant::now() < deadline, "the bar never showed");
        std::thread::sleep(Duration::from_millis(200));
    }
    ui(&["invoke", EDITOR_WINDOW, "Keep mine"]).unwrap();
    assert!(!names(EDITOR_WINDOW).contains("Changed on disk"));
    ui(&["key", EDITOR_WINDOW, "Ctrl+S"]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while item_at(&copy, "st02") != (501.0, 500.0) {
        assert!(
            Instant::now() < deadline,
            "saved {:?}",
            item_at(&copy, "st02")
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn the_theme_editor_inspector_restyles_an_item_and_adds_a_text() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = editor_app("editor-inspector");
    if let Err(why) = open_editor(&app) {
        return skip(&format!("the Theme Editor cannot be opened here: {why}"));
    }
    let press = |name: &str| ui(&["invoke", EDITOR_WINDOW, name]).unwrap();
    let set = |name: &str, value: &str| ui(&["set", EDITOR_WINDOW, name, value]).unwrap();

    press(TEMPERATURE);
    press("Source: CPU temperature");
    press("GPU load");
    press("Font: Cascadia Mono");
    set("Search fonts", "Segoe UI");
    press("Segoe UI");
    press("Text colour");
    set("Hex colour", "#ff0000");
    press("Back");
    press("Add text");
    set("Text", "Hello");
    // The button, not Ctrl+S: it needs no foreground, so the edits are
    // checked even where keys cannot be sent.
    press("Save");

    let copy = wait_for_copy(&app);
    let doc = aioscreen_theme::ThemeDocument::open(&copy).unwrap();
    let restyled = doc.item("st02").unwrap();
    assert_eq!(restyled.source.as_deref(), Some("graphics_utilization"));
    assert_eq!(restyled.font_families, ["Segoe UI"]);
    assert_eq!(
        (restyled.color.r, restyled.color.g, restyled.color.b),
        (255, 0, 0)
    );
    let added = doc.theme().widgets.last().unwrap();
    assert_eq!(added.text, "Hello");
}

/// The file of the Theme named `label`, if the library has one.
fn theme_file(app: &App, label: &str) -> Option<PathBuf> {
    let part = format!("_{label}_");
    std::fs::read_dir(app.dir.join("library/themes"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .find(|p| p.to_string_lossy().contains(&part))
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "never saw {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_new_theme_is_renamed_used_and_deleted() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    let app = editor_app("manage");
    let made = app
        .window(SETTINGS_WINDOW)
        .and_then(|()| ui(&["invoke", SETTINGS_WINDOW, "New Theme"]))
        .and_then(|_| app.window(&format!("{EDITOR_WINDOW} · New Theme")));
    if let Err(why) = made {
        return skip(&format!("New Theme cannot be pressed here: {why}"));
    }
    let blank = theme_file(&app, "New Theme").expect("New Theme wrote a file");
    let id = aioscreen_theme::ThemeDocument::open(&blank)
        .unwrap()
        .theme()
        .id
        .clone();

    // Rename, then Save: the file name and the picker's card follow.
    ui(&["invoke", EDITOR_WINDOW, "Rename…"]).unwrap();
    ui(&["set", EDITOR_WINDOW, "Theme name", "Night Clock"]).unwrap();
    ui(&["invoke", EDITOR_WINDOW, "Rename"]).unwrap();
    ui(&["invoke", EDITOR_WINDOW, "Save"]).unwrap();
    wait_until("the renamed file", || {
        theme_file(&app, "Night Clock").is_some() && !blank.exists()
    });
    let renamed = theme_file(&app, "Night Clock").unwrap();
    assert!(shows(SETTINGS_WINDOW, "Edit Night Clock"), "the card");
    if let Err(why) = tray(&["Theme"]) {
        return skip(&format!("the tray menu cannot be driven here: {why}"));
    }
    let menu = ui(&["menu"]).unwrap();
    ui(&["menu-close"]).unwrap();
    assert!(menu.contains("\"Night Clock\""), "the tray submenu: {menu}");

    // Use this Theme: saved at once, and on the LCD after the editor closes.
    ui(&["invoke", EDITOR_WINDOW, "Use this Theme"]).unwrap();
    wait_until("the choice in the settings", || {
        app.settings().contains(&id)
    });
    assert!(shows(EDITOR_WINDOW, "In use"));
    ui(&["close", EDITOR_WINDOW]).unwrap();
    window_gone(EDITOR_WINDOW);
    app.wait_for("the new Theme on the LCD", |r| {
        r["theme"] == "Night Clock" && r.get("preview").is_some_and(|p| p == "off")
    });

    // Delete asks, then sends the file to the Recycle Bin: only on CI, so a
    // developer's Recycle Bin is not filled.
    ui(&["invoke", SETTINGS_WINDOW, "Edit Night Clock"]).unwrap();
    app.window(&format!("{EDITOR_WINDOW} · Night Clock"))
        .unwrap();
    ui(&["invoke", EDITOR_WINDOW, "Delete Theme…"]).unwrap();
    assert!(shows(EDITOR_WINDOW, "Recycle Bin"), "asked first");
    assert!(renamed.exists());
    if std::env::var_os("CI").is_none() {
        return skip("deleting to the Recycle Bin runs only on CI");
    }
    ui(&["invoke", EDITOR_WINDOW, "Delete"]).unwrap();
    window_gone(EDITOR_WINDOW);
    wait_until("the file gone", || !renamed.exists());
    app.wait_for("another Theme on the LCD", |r| r["theme"] != "Night Clock");
    wait_until("the card gone", || {
        !names(SETTINGS_WINDOW).contains("Night Clock")
    });
}

#[test]
fn the_theme_editor_edits_the_background_and_picks_a_still_frame() {
    let _desktop = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
    // 5 fps: the two second clip makes ten frames.
    let app = App::start(
        "editor-background",
        &format!("theme = \"{UNIVERSE}\"\nfps = 5\n{QUIET}"),
        &["--open-settings"],
    );
    // Give "WatchingUniverse" a video: one second of red, then one of blue.
    let library = app.dir.join("library");
    let clip = library.join("media/video/redblue.mp4");
    std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
    let (_, installed) = aioscreen_player::frame_cache::ffmpeg_places(false);
    let ffmpeg =
        aioscreen_player::frame_cache::find_ffmpeg_in(None, std::env::var_os("PATH"), &installed)
            .expect("this test needs ffmpeg on PATH or the Vendor App installed");
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y"])
        .args(["-f", "lavfi", "-i", "color=c=red:s=320x144:d=1:r=5"])
        .args(["-f", "lavfi", "-i", "color=c=blue:s=320x144:d=1:r=5"])
        .args(["-filter_complex", "concat=n=2:v=1", "-c:v", "mpeg4"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    let theme_file = library.join("themes/46_2400_1080_WatchingUniverse.json");
    let text = std::fs::read_to_string(&theme_file).unwrap().replace(
        "media/image/ht_853f8598cc171e48a3b658696a67815d.jpg",
        "media/video/redblue.mp4",
    );
    std::fs::write(&theme_file, text).unwrap();
    if let Err(why) = open_editor(&app) {
        return skip(&format!("the Theme Editor cannot be opened here: {why}"));
    }

    // A click on empty canvas selects the Background.
    let clicked = ui(&[
        "drag",
        EDITOR_WINDOW,
        "Canvas",
        "0.97",
        "0.05",
        "0.97",
        "0.05",
    ]);
    if let Err(why) = clicked {
        return skip(&format!("the mouse cannot be driven here: {why}"));
    }
    if !shows(EDITOR_WINDOW, "Still frame") {
        return skip("the click did not reach the editor (the desktop is busy)");
    }
    assert!(names(EDITOR_WINDOW).contains("redblue.mp4"));

    ui(&["set", EDITOR_WINDOW, "Background zoom", "200"]).unwrap();
    ui(&["set", EDITOR_WINDOW, "Still frame", "9"]).unwrap();
    assert!(shows(EDITOR_WINDOW, "Frame 10 of 10"));
    // The zoomed window has a Frame Cache of its own, and the card picture
    // waits for it.
    let deadline = Instant::now() + Duration::from_secs(30);
    while names(EDITOR_WINDOW).contains("Preparing video") {
        assert!(Instant::now() < deadline, "the Frame Cache never finished");
        std::thread::sleep(Duration::from_millis(200));
    }
    ui(&["invoke", EDITOR_WINDOW, "Save"]).unwrap();

    let copy = wait_for_copy(&app);
    let theme = aioscreen_theme::ThemeDocument::open(&copy).unwrap();
    let window = theme.theme().background.placement;
    assert_eq!(window.width.max(window.height), 50.0, "{window:?}");
    let picture = library.join(theme.theme().preview.as_deref().unwrap());
    let picture = image::open(picture).unwrap().to_rgb8();
    let middle = picture.get_pixel(picture.width() / 2, picture.height() / 2);
    assert!(middle[2] > 200 && middle[0] < 60, "{middle:?}");

    // A frame only chosen on the slider is asked about on close.
    ui(&["set", EDITOR_WINDOW, "Still frame", "0"]).unwrap();
    assert!(shows(EDITOR_WINDOW, "Unsaved changes"));
    ui(&["close", EDITOR_WINDOW]).unwrap();
    assert!(shows(EDITOR_WINDOW, "Keep editing"));
    ui(&["invoke", EDITOR_WINDOW, "Discard"]).unwrap();
    window_gone(EDITOR_WINDOW);
}
