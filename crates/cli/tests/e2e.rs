//! End to end: the real `aioscreen` binary plays a Theme on a made-up LCD
//! (`--dry-run`) while real windows change the PC's state, and every check
//! reads Diag and Frame Tap, not a window.
//!
//! Triggers arrive with #6. Until then the player ignores the PC, so each
//! scenario asserts that the state the harness created is real (the window
//! really is maximized, fullscreen, focused) and that the player stays
//! Playing; `expected_state` is the one place that changes when Triggers land.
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
}

impl Player {
    /// Starts `play Space` on the made-up LCD, with Diag on or off.
    fn start(diag: bool) -> Self {
        let pipe = unique("pipe");
        let tap = std::env::temp_dir().join(unique("tap"));
        let library =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library");
        let mut cmd = Command::new(PLAYER);
        cmd.args(["play", "Space", "--dry-run", "--seconds", "120", "--tap"])
            .arg(&tap)
            .arg("--library")
            .arg(library);
        if diag {
            cmd.args(["--diag-pipe", &pipe]);
        }
        let child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let player = Self { child, pipe, tap };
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
    }
}

/// A `testwin` window and what it reported once it was up.
struct Window {
    child: Child,
    info: HashMap<String, String>,
}

impl Window {
    fn open(args: &[&str]) -> Self {
        let mut child = Command::new(TESTWIN)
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

/// What the player should do while a scenario holds. Triggers (#6) turn this
/// into the defaults (TODO #6: until then these scenarios only prove the
/// harness; the reaction is asserted vacuously): maximized pauses, fullscreen stops, and so on.
fn expected_state(_scenario: &str) -> &'static str {
    "playing"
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
    assert_eq!((frame.width(), frame.height()), (1200, 540));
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

#[test]
fn a_maximized_window_on_each_monitor_is_really_maximized() {
    let player = Player::start(true);
    for monitor in 0..monitor_count() {
        let window = Window::open(&["--mode", "maximized", "--monitor", &monitor.to_string()]);
        assert!(
            window.is("zoomed") && window.is("covers_monitor"),
            "{:?}",
            window.info
        );
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(player.report()["state"], expected_state("maximized"));
    }
}

#[test]
fn a_fullscreen_window_on_each_monitor_covers_it() {
    let player = Player::start(true);
    for monitor in 0..monitor_count() {
        let window = Window::open(&["--mode", "fullscreen", "--monitor", &monitor.to_string()]);
        assert!(
            window.is("covers_monitor") && !window.is("zoomed"),
            "{:?}",
            window.info
        );
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(player.report()["state"], expected_state("fullscreen"));
    }
}

#[test]
fn a_focused_window_takes_the_foreground() {
    let player = Player::start(true);
    let window = Window::open(&["--mode", "normal"]);
    if !window.is("foreground") {
        return skip("Windows refused foreground to a background process on this machine");
    }
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(player.report()["state"], expected_state("focus"));
}

#[test]
fn a_playing_tone_is_a_real_audio_session() {
    let player = Player::start(true);
    let window = Window::open(&["--mode", "normal", "--tone"]);
    if window.info["tone"] != "playing" {
        return skip("no audio device here, so the tone scenario cannot run");
    }
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(player.report()["state"], expected_state("audio"));
}
