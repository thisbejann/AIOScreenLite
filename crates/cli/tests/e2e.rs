//! End to end: the real `aioscreen` binary plays a Theme on a made-up LCD
//! (`--dry-run`) while real windows change the PC's state, and every check
//! reads Diag and Frame Tap, not a window.
//!
//! Triggers (#6) move the player between Playing States, so each scenario
//! creates a real PC state with a window or a tone it spawns, and asserts the
//! Playback State and reason Diag reports. Only the Trigger under test is
//! switched on in the settings file, so other windows on the machine do not
//! decide the result; a scenario that finds the PC already in that state
//! before it starts says so and skips.
//!
//! Scenarios that need hardware the machine lacks (no audio device on CI,
//! the OS refusing foreground to a background process) print `SKIPPED` with
//! the reason and pass; run with `--nocapture` to see them.
#![cfg(windows)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const PLAYER: &str = env!("CARGO_BIN_EXE_aioscreen");
const TESTWIN: &str = env!("CARGO_BIN_EXE_testwin");

static NEXT: AtomicU32 = AtomicU32::new(0);

fn unique(what: &str) -> String {
    format!(
        "aioscreen-e2e-{what}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn parse(text: &str) -> HashMap<String, String> {
    text.split_whitespace()
        .filter_map(|w| w.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

struct Player {
    child: Child,
    pipe: String,
    tap: PathBuf,
    settings_file: PathBuf,
}

/// Settings with every Trigger set to keep running, so the PC cannot move
/// the player; scenarios switch on the one they test.
const QUIET: &str = "debounce_ms = 300\n[triggers]\nfocused = \"keep\"\nmaximized = \"keep\"\nfullscreen = \"keep\"\naudio = \"keep\"\ndisplay_asleep = \"keep\"\n";

/// `QUIET` with one Trigger set.
fn only(trigger: &str, action: &str) -> String {
    QUIET.replace(
        &format!("{trigger} = \"keep\""),
        &format!("{trigger} = \"{action}\""),
    )
}

impl Player {
    /// Starts `play Space` on the made-up LCD with every Trigger off, with
    /// Diag on or off.
    fn start(diag: bool) -> Self {
        Self::with_settings(diag, QUIET)
    }

    /// Like [`start`](Self::start), following `settings` (TOML).
    fn with_settings(diag: bool, settings: &str) -> Self {
        let settings_file = std::env::temp_dir().join(format!("{}.toml", unique("settings")));
        std::fs::write(&settings_file, settings).unwrap();
        let pipe = unique("pipe");
        let tap = std::env::temp_dir().join(unique("tap"));
        let library =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library");
        let mut cmd = Command::new(PLAYER);
        cmd.args(["play", "Space", "--dry-run", "--seconds", "120", "--tap"])
            .arg(&tap)
            .arg("--library")
            .arg(library)
            .arg("--settings")
            .arg(&settings_file)
            .arg("--test-signals");
        if diag {
            cmd.args(["--diag-pipe", &pipe]);
        }
        let child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let player = Self {
            child,
            pipe,
            tap,
            settings_file,
        };
        if diag {
            player.wait_for(|r| r["frames_sent"].parse::<u32>().unwrap() >= 1);
        }
        player
    }

    fn diag(&self) -> Option<HashMap<String, String>> {
        let out = Command::new(PLAYER)
            .args(["diag", "--pipe", &self.pipe])
            .output()
            .unwrap();
        out.status.success().then(|| {
            String::from_utf8(out.stdout)
                .unwrap()
                .lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect()
        })
    }

    fn report(&self) -> HashMap<String, String> {
        self.diag().expect("the player answers on its Diag pipe")
    }

    fn wait_for(&self, done: impl Fn(&HashMap<String, String>) -> bool) -> HashMap<String, String> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(r) = self.diag() {
                if done(&r) {
                    return r;
                }
            }
            assert!(
                Instant::now() < deadline,
                "the player never reached the state"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn tapped(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.tap)
            .map(|dir| {
                dir.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".jpg"))
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.tap);
        let _ = std::fs::remove_file(&self.settings_file);
    }
}

/// A `testwin` window and what it reported once it was up.
struct Window {
    child: Child,
    info: HashMap<String, String>,
}

impl Window {
    fn open(args: &[&str]) -> Self {
        Self::open_exe(TESTWIN.as_ref(), args)
    }

    fn open_exe(exe: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(exe)
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.starts_with("ready"), "testwin said {line:?}");
        Self {
            child,
            info: parse(&line),
        }
    }

    fn is(&self, key: &str) -> bool {
        self.info[key] == "true"
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A file in the temp folder, deleted when dropped, even when the test fails
/// or skips. Windows keeps an exe locked a moment after its process exits,
/// so the delete is retried briefly.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        for _ in 0..40 {
            if std::fs::remove_file(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Reports a scenario the machine cannot run. The test still passes, so the
/// skip goes to the output and, on CI, to the job summary.
fn skip(why: &str) {
    eprintln!("SKIPPED: {why}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(summary) {
            let _ = writeln!(file, "- E2E scenario skipped: {why}");
        }
    }
}

fn monitor_count() -> usize {
    // testwin exits with status 2 for a monitor that does not exist.
    (0..8)
        .take_while(|n| {
            Command::new(TESTWIN)
                .args(["--monitor", &n.to_string(), "--seconds", "0"])
                .output()
                .map(|o| o.status.code() != Some(2))
                .unwrap_or(false)
        })
        .count()
}

#[test]
fn diag_and_frame_tap_describe_a_static_theme() {
    let player = Player::start(true);
    std::thread::sleep(Duration::from_millis(2600));
    let report = player.report();
    assert_eq!(report["state"], "playing");
    assert_eq!(report["theme"], "Space");
    assert!(
        report["lcd"].starts_with("connected model=D215"),
        "{}",
        report["lcd"]
    );
    // A static Theme costs one frame, then keep-alives only.
    assert_eq!(report["frames_sent"], "1");
    assert!(report["keep_alives"].parse::<u32>().unwrap() >= 2);
    assert!(report["working_set_mb"].parse::<f64>().unwrap() < 50.0);

    let tapped = player.tapped();
    assert_eq!(tapped.len(), 1, "{tapped:?}");
    assert!(tapped[0].ends_with("_playing.jpg"), "{}", tapped[0]);
    let frame = image::open(player.tap.join(&tapped[0])).expect("the tapped frame is a JPEG");
    // The panel is portrait, mounted at 90 degrees: 1200×540 content goes
    // out turned into 540×1200 frames (issue #16).
    assert_eq!((frame.width(), frame.height()), (540, 1200));
}

#[test]
fn diag_serves_nothing_unless_asked() {
    let player = Player::start(false);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        player.diag().is_none(),
        "no pipe unless --diag asks for one"
    );
    assert_eq!(player.tapped().len(), 1, "the tap still works on its own");
}

#[test]
fn diag_without_a_player_says_so() {
    let out = Command::new(PLAYER)
        .args(["diag", "--pipe", &unique("absent")])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no player answers"));
}

impl Player {
    fn state(&self) -> String {
        self.report()["state"].clone()
    }

    /// Waits for `state`, then returns the report.
    fn wait_state(&self, state: &str) -> HashMap<String, String> {
        self.wait_for(|r| r["state"] == state)
    }

    /// Whether the PC leaves the player Playing before any scenario window.
    fn calm(&self) -> bool {
        std::thread::sleep(Duration::from_millis(900));
        self.state() == "playing"
    }

    fn save_settings(&self, settings: &str) {
        std::fs::write(&self.settings_file, settings).unwrap();
    }
}

#[test]
fn a_maximized_window_on_each_monitor_pauses_and_closing_it_resumes() {
    let player = Player::with_settings(true, &only("maximized", "pause"));
    let calm = player.calm();
    if !calm {
        skip("another maximized window is open on this PC, so only the detection is proven");
    }
    for monitor in 0..monitor_count() {
        let window = Window::open(&["--mode", "maximized", "--monitor", &monitor.to_string()]);
        // A maximized window covers the work area, not the taskbar.
        assert!(window.is("zoomed"), "{:?}", window.info);
        let report = player
            .wait_for(|r| r["pc"].contains("maximized=true [") && r["pc"].contains("testwin.exe"));
        assert!(report["pc"].contains("testwin.exe"), "{report:?}");
        let report = player.wait_state("paused");
        assert!(report["reason"].contains("maximized"), "{report:?}");
        drop(window);
        if calm {
            player.wait_state("playing");
        }
    }
}

#[test]
fn a_fullscreen_window_on_each_monitor_stops_and_closing_it_resumes() {
    let player = Player::with_settings(true, &only("fullscreen", "stop"));
    let calm = player.calm();
    if !calm {
        skip("a fullscreen window is open on this PC, so only the detection is proven");
    }
    for monitor in 0..monitor_count() {
        let window = Window::open(&["--mode", "fullscreen", "--monitor", &monitor.to_string()]);
        assert!(
            window.is("covers_monitor") && !window.is("zoomed"),
            "{:?}",
            window.info
        );
        let report = player.wait_for(|r| r["pc"].contains("fullscreen=true [testwin.exe"));
        assert!(report["pc"].contains("testwin.exe"), "{report:?}");
        let report = player.wait_state("stopped");
        assert!(report["reason"].contains("fullscreen"), "{report:?}");
        drop(window);
        if calm {
            player.wait_state("playing");
        }
    }
}

#[test]
fn a_focused_window_pauses_when_the_focus_trigger_says_so() {
    let player = Player::with_settings(true, &only("focused", "pause"));
    let window = Window::open(&["--mode", "normal"]);
    if !window.is("foreground") {
        return skip("Windows refused foreground to a background process on this machine");
    }
    let report = player.wait_state("paused");
    assert!(report["reason"].contains("focused"), "{report:?}");
    assert!(report["pc"].contains("testwin.exe"), "{report:?}");
}

#[test]
fn a_playing_tone_pauses_when_the_audio_trigger_says_so_and_silence_resumes() {
    let player = Player::with_settings(true, &only("audio", "pause"));
    let window = Window::open(&["--mode", "normal", "--tone"]);
    if window.info["tone"] != "playing" {
        return skip("no audio device here, so the tone scenario cannot run");
    }
    // A virtual output device (CI runners) accepts the tone but its meter
    // reads silence: nothing for the Trigger to hear.
    let heard = (0..30).any(|_| {
        std::thread::sleep(Duration::from_millis(250));
        player.report()["pc"].contains("audio=true")
    });
    if !heard {
        return skip("the output device's meter reads silence, so the tone cannot be heard");
    }
    let report = player.wait_state("paused");
    assert!(report["reason"].contains("audio"), "{report:?}");
    drop(window);
    player.wait_state("playing");
}

#[test]
fn a_display_going_to_sleep_turns_the_lcd_off_and_waking_it_resumes() {
    let player = Player::with_settings(true, &only("display_asleep", "lcd-off"));
    let post = |state: &str| {
        let out = Command::new(TESTWIN)
            .args([
                "--post-display",
                state,
                "--player",
                &player.child.id().to_string(),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    };
    post("off");
    let report = player.wait_state("lcd-off");
    assert!(report["reason"].contains("display asleep"), "{report:?}");
    let frames = report["frames_sent"].clone();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(
        player.report()["frames_sent"],
        frames,
        "nothing drawn while off"
    );
    post("on");
    player.wait_state("playing");
}

#[test]
fn an_app_rule_binds_an_action_to_a_program_while_it_runs_or_has_focus() {
    // A copy of testwin under a name of its own, so windows of the tests
    // running alongside cannot match the rule. While it runs, stop.
    let name = format!("{}.exe", unique("rulewin"));
    // Declared before any window, so every window has exited when it goes.
    let copy = TempFile(std::env::temp_dir().join(&name));
    std::fs::copy(TESTWIN, &copy.0).unwrap();
    let exe = copy.0.as_path();
    let program = name.clone();
    let rule = |when: &str| {
        format!(
            "{QUIET}\n[[app_rule]]\nprogram = \"{program}\"\nwhen = \"{when}\"\naction = \"stop\"\n"
        )
    };
    let player = Player::with_settings(true, &rule("running"));
    assert_eq!(player.state(), "playing");
    {
        let _window = Window::open_exe(exe, &["--mode", "normal"]);
        let report = player.wait_state("stopped");
        assert!(
            report["reason"].starts_with(&format!("App Rule: {name} running")),
            "{report:?}"
        );
    }
    player.wait_state("playing");

    // Focused: only while its window has the foreground.
    player.save_settings(&rule("focused"));
    let window = Window::open_exe(exe, &["--mode", "normal"]);
    if !window.is("foreground") {
        return skip("Windows refused foreground to a background process on this machine");
    }
    // The saved file applies within a second; until then the old rule holds.
    let report = player.wait_for(|r| r["reason"].starts_with(&format!("App Rule: {name} focused")));
    assert_eq!(report["state"], "stopped", "{report:?}");
}

#[test]
fn an_alt_tab_flicker_is_suppressed_and_a_steady_change_is_applied() {
    let mut settings = only("fullscreen", "stop");
    settings = settings.replace("debounce_ms = 300", "debounce_ms = 2500");
    let player = Player::with_settings(true, &settings);
    if !player.calm() {
        return skip("a fullscreen window is already open on this PC");
    }
    let before = player.report()["frames_sent"].clone();
    // Up for under a second: well inside the 2.5 s debounce.
    let window = Window::open(&["--mode", "fullscreen"]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(player.state(), "playing", "still inside the debounce");
    drop(window);
    std::thread::sleep(Duration::from_millis(3500));
    let report = player.report();
    assert_eq!(
        report["state"], "playing",
        "the flicker changed nothing: {report:?}"
    );
    assert_eq!(report["frames_sent"], before, "and the LCD saw nothing");

    let _steady = Window::open(&["--mode", "fullscreen"]);
    player.wait_state("stopped");
}

#[test]
fn saving_the_settings_file_applies_to_the_running_player() {
    let player = Player::with_settings(true, QUIET);
    if !player.calm() {
        return skip("the PC is not calm");
    }
    let _window = Window::open(&["--mode", "maximized"]);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(
        player.state(),
        "playing",
        "maximized keeps running in this file"
    );
    player.save_settings(&only("maximized", "pause"));
    let report = player.wait_state("paused");
    assert!(report["settings"].contains("ok"), "{report:?}");
}
