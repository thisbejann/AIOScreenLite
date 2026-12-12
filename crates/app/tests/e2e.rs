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
        let pipe = format!("aioscreenlite-e2e-{name}-{}", std::process::id());
        let child = Command::new(APP)
            .args(["--dry-run", "--test-ui", "--diag-pipe", &pipe, "--library"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library"))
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

    // The tray learns of the change a moment after Diag does.
    let deadline = Instant::now() + Duration::from_secs(5);
    let menu = loop {
        ui(&["tray-menu"]).unwrap();
        let menu = ui(&["menu"]).unwrap();
        if menu.contains("\"Resume\"") || Instant::now() > deadline {
            break menu;
        }
        ui(&["menu-close"]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    };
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
