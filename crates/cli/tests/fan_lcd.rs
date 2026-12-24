//! The real `aioscreen` binary on a made-up fan LCD (`--dry-run=fan`, issue
//! #57). Opens no window and no serial port.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("aioscreen-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("library/themes")).unwrap();
        fs::create_dir_all(dir.join("library/media")).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A 480×480 picture, red left of the middle and blue right of it, and
    /// Themes of three shapes that show it.
    fn with_themes(self) -> Self {
        image::RgbImage::from_fn(480, 480, |x, _| {
            image::Rgb(if x < 240 { [255, 0, 0] } else { [0, 0, 255] })
        })
        .save(self.path("library/media/halves.png"))
        .unwrap();
        for (n, w, h) in [(1, 480, 480), (2, 360, 360), (3, 320, 480)] {
            let json = format!(
                r#"{{"deviceWidth":{w},"deviceHeight":{h},"id":"ID{n}","label":"T{w}x{h}","bgMedia":["media/halves.png"]}}"#
            );
            fs::write(self.path(&format!("library/themes/{n}_{w}_{h}.json")), json).unwrap();
        }
        self
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn aioscreen(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_aioscreen"))
        .args(args)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(text).unwrap())
}

fn first_frame(dir: &Path) -> image::RgbImage {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    image::open(&files[0]).unwrap().to_rgb8()
}

#[test]
fn lcds_lists_port_kind_model_uid_and_size() {
    let (ok, text) = aioscreen(&["lcds", "--dry-run"]);
    assert!(ok, "{text}");
    let rows: Vec<Vec<&str>> = text
        .lines()
        .filter(|line| line.contains("DRYRUN"))
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(
        rows,
        [
            [
                "DRY1",
                "AIO",
                "2400x1080",
                "DRYRUN",
                "D215-NOR-JD9365-6.67inch-hor"
            ],
            [
                "DRY2",
                "fan",
                "360x360",
                "DRYRUN-FAN",
                "TXW818-ST7716-1.5inch-hor"
            ],
        ]
    );
}

#[test]
fn themes_lists_the_square_themes_for_a_fan() {
    let scratch = Scratch::new("themes").with_themes();
    let library = scratch.path("library");
    let (ok, text) = aioscreen(&[
        "themes",
        "--dry-run=fan",
        "--library",
        library.to_str().unwrap(),
    ]);
    assert!(ok, "{text}");
    assert!(text.contains("Themes for 360x360:"), "{text}");
    assert!(
        text.contains("T480x480") && text.contains("T360x360"),
        "{text}"
    );
    assert!(!text.contains("T320x480"), "{text}");
    assert!(text.contains("(ID1, scaled from 480x480)"), "{text}");
    assert!(text.contains("(ID2)"), "{text}");
}

#[test]
fn play_turns_a_theme_on_a_fan_and_says_what_limits_the_rate() {
    let scratch = Scratch::new("play").with_themes();
    let (library, tap) = (scratch.path("library"), scratch.path("tap"));
    let settings = scratch.path("settings.toml");
    fs::write(&settings, "").unwrap();
    let (ok, text) = aioscreen(&[
        "play",
        "T480x480",
        "--dry-run=fan",
        "--rotate",
        "90",
        "--seconds",
        "1",
        "--no-signals",
        "--library",
        library.to_str().unwrap(),
        "--settings",
        settings.to_str().unwrap(),
        "--tap",
        tap.to_str().unwrap(),
    ]);
    assert!(ok, "{text}");
    assert!(text.contains(" fps: 1 frames in "), "{text}");
    assert!(text.contains("limited by the Theme"), "{text}");
    // The panel is mounted at 180 degrees, so the frame is upside down to a
    // viewer: red, turned from the left to the top, is at the bottom of it.
    let frame = first_frame(&tap);
    assert_eq!(frame.dimensions(), (360, 360));
    let (top, bottom) = (frame.get_pixel(180, 20).0, frame.get_pixel(180, 340).0);
    assert!(bottom[0] > 150 && bottom[2] < 60, "bottom is {bottom:?}");
    assert!(top[2] > 150 && top[0] < 60, "top is {top:?}");
}

#[test]
fn show_takes_any_whole_degree() {
    let scratch = Scratch::new("show").with_themes();
    let picture = scratch.path("library/media/halves.png");
    let picture = picture.to_str().unwrap();
    for lcd in ["--dry-run", "--dry-run=fan"] {
        for degrees in ["0", "5", "90", "178", "-5"] {
            let (ok, text) = aioscreen(&["show", picture, "--once", lcd, "--rotate", degrees]);
            assert!(ok, "{lcd} {degrees}: {text}");
        }
    }
    let (ok, text) = aioscreen(&["show", picture, "--once", "--dry-run", "--rotate", "half"]);
    assert!(!ok && text.contains("whole degrees"), "{text}");
}
