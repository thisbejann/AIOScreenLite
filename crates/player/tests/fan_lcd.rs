//! A fan LCD (issue #57): a made-up 360×360 panel plays a 480×480 Theme,
//! scaled and turned by any whole degree. Frame Tap is the picture checked.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_lcd::protocol::{encode_command, Command as Wire};
use aioscreen_lcd::Lcd;
use aioscreen_player::fake::{FakeClock, FakeSensors};
use aioscreen_player::frame_cache::{ffmpeg_places, find_ffmpeg_in};
use aioscreen_player::{
    number_picture, Clock, FrameTap, LocalTime, Player, Rotation, Scene, Settings, TriggerAction,
    VideoOptions,
};
use aioscreen_theme::{Library, Theme};
use common::fonts;
use image::RgbImage;

const RED: [u8; 3] = [204, 0, 0];
const GREEN: [u8; 3] = [0, 204, 0];
const BLUE: [u8; 3] = [0, 0, 204];
const WHITE: [u8; 3] = [204, 204, 204];
const BLACK: [u8; 3] = [0, 0, 0];

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("aioscreen-fan-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("library/themes")).unwrap();
        fs::create_dir_all(dir.join("library/media")).unwrap();
        Self(dir)
    }

    fn library(&self) -> Library {
        Library::new(self.0.join("library"))
    }

    /// Saves a 480×480 Theme on `media` with `children`, and reads it back.
    fn theme(&self, media: &str, children: &str) -> Theme {
        let json = format!(
            r#"{{"deviceWidth":480,"deviceHeight":480,"id":"FAN","label":"Fan","bgConfig":{{}},"bgMedia":["media/{media}"],"children":{children}}}"#
        );
        fs::write(self.0.join("library/themes/1_480_480_Fan.json"), json).unwrap();
        self.library().themes_for(360, 360).unwrap().remove(0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A made-up square LCD of `side` pixels, mounted at 180 degrees like a fan's.
fn square_lcd(side: u32) -> Lcd<FakeTransport> {
    let json = format!(
        r#"{{"data":{{"uid":"FA0000000001","width":{side},"height":{side},"angle":180,"model":"TXW818-ST7716-1.5inch-hor","version":"3.2","region":"fanCoolDevice_v4"}}}}"#
    );
    let reply = encode_command(Wire::GetDeviceInfo, json.as_bytes());
    Lcd::connect(FakeTransport::replying([reply])).expect("handshake")
}

fn ffmpeg() -> PathBuf {
    // PATH on purpose: CI runs elevated, where the player itself skips PATH.
    let (_, installed) = ffmpeg_places(false);
    find_ffmpeg_in(None, std::env::var_os("PATH"), &installed).expect("these tests need ffmpeg")
}

/// One second of 480×480 video at 10 fps: red and green over blue and white
/// quarters, with a black box that moves right from the centre.
fn quarters_clip(path: &Path) {
    let quarters = "color=red:s=480x480:r=10:d=1,\
        drawbox=x=240:y=0:w=240:h=240:c=lime:t=fill,\
        drawbox=x=0:y=240:w=240:h=240:c=blue:t=fill,\
        drawbox=x=240:y=240:w=240:h=240:c=white:t=fill";
    let status = Command::new(ffmpeg())
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", quarters])
        .args(["-f", "lavfi", "-i", "color=black:s=60x60:r=10:d=1"])
        .args(["-filter_complex", "[0][1]overlay=x=210+n*8:y=210"])
        .args(["-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not make the clip");
}

fn options(scratch: &Scratch, degrees: i32) -> VideoOptions {
    VideoOptions {
        ffmpeg: Some(ffmpeg()),
        cache_root: scratch.0.join("cache"),
        cache_limit_bytes: 1 << 30,
        fps: 10,
        rotation: Rotation::from_degrees(degrees),
    }
}

/// Plays `theme` for a second and returns what Frame Tap wrote, the way up
/// it is seen on a panel mounted at 180 degrees.
fn tapped(scratch: &Scratch, theme: &Theme, side: u32, degrees: i32) -> Vec<RgbImage> {
    let lcd = square_lcd(side);
    let info = lcd.info().clone();
    let video = options(scratch, degrees);
    let scene = Scene::open(theme, &scratch.library(), &info, &video, &mut fonts()).unwrap();
    let dir = scratch.0.join(format!("tap-{side}-{degrees}"));
    let mut player = Player::new(
        lcd,
        scene.renderer,
        scene.backdrop,
        FakeSensors::with("cpuLayout_temperature", 45.0),
        FakeClock::starting_at(LocalTime::new(2026, 12, 24, 10, 0, 0)),
    )
    .with_tap(FrameTap::create(&dir, 100).unwrap());
    player
        .run(|clock| clock.monotonic() < Duration::from_secs(1))
        .unwrap();
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    files
        .iter()
        .map(|file| {
            let jpeg = fs::read(file).unwrap();
            assert!(jpeg.len() <= info.max_frame_bytes());
            let image = image::load_from_memory(&jpeg).unwrap().to_rgb8();
            assert_eq!(image.dimensions(), (side, side));
            image::imageops::rotate180(&image)
        })
        .collect()
}

#[track_caller]
fn assert_colour(image: &RgbImage, (x, y): (u32, u32), expected: [u8; 3]) {
    let actual = image.get_pixel(x, y).0;
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) < 40),
        "({x}, {y}) is {actual:?}, not {expected:?}"
    );
}

#[test]
fn a_480_video_theme_plays_scaled_and_turned_on_a_360_lcd() {
    let scratch = Scratch::new("video");
    quarters_clip(&scratch.0.join("library/media/quarters.mp4"));
    let theme = scratch.theme("quarters.mp4", "[]");
    let corners = [(3, 3), (356, 3), (3, 356), (356, 356)];

    let upright = tapped(&scratch, &theme, 360, 0);
    assert_eq!(upright.len(), 10, "every frame of the second is sent");
    for (at, colour) in corners.into_iter().zip([RED, GREEN, BLUE, WHITE]) {
        assert_colour(&upright[0], at, colour);
    }
    // The box is 45 pixels wide on the panel and moves 6 a frame.
    assert_colour(&upright[0], (180, 180), BLACK);
    assert_colour(&upright[9], (170, 170), RED);
    assert_colour(&upright[9], (234, 170), BLACK);

    // A quarter turn clockwise: what was on the left is on top.
    let quarter = tapped(&scratch, &theme, 360, 90);
    for (at, colour) in corners.into_iter().zip([BLUE, RED, WHITE, GREEN]) {
        assert_colour(&quarter[0], at, colour);
    }
    assert_colour(&quarter[9], (190, 234), BLACK);

    // Five degrees: the corners turn out of view, and the red-green edge,
    // 150 pixels above the centre, moves 13 pixels right.
    let tilted = tapped(&scratch, &theme, 360, 5);
    assert_eq!(tilted.len(), 10);
    for at in corners {
        assert_colour(&tilted[0], at, BLACK);
    }
    assert_colour(&upright[0], (187, 31), GREEN);
    assert_colour(&tilted[0], (187, 31), RED);
    assert_colour(&tilted[0], (200, 31), GREEN);

    // Another size and each rotation have a Frame Cache of their own, and
    // playing again builds none.
    tapped(&scratch, &theme, 240, 0);
    let caches = || fs::read_dir(scratch.0.join("cache")).unwrap().count();
    assert_eq!(caches(), 4);
    fs::remove_dir_all(scratch.0.join("tap-360-5")).unwrap();
    assert_eq!(tapped(&scratch, &theme, 360, 5), tilted);
    assert_eq!(caches(), 4);
}

#[test]
fn widgets_turn_with_the_background() {
    let scratch = Scratch::new("widgets");
    // Grey, so both light and dark text show.
    RgbImage::from_pixel(480, 480, image::Rgb([90, 120, 150]))
        .save(scratch.0.join("library/media/grey.png"))
        .unwrap();
    let theme = scratch.theme(
        "grey.png",
        r##"[{"id":"1_t","type":"text","children":{"x":120,"y":60,"text":"FAN 88","align":"left","fontFamily":"Cascadia Mono","fontSize":70,"color":"255,255,255,1"},"scale":[1,1]}]"##,
    );
    let upright = tapped(&scratch, &theme, 360, 0).remove(0);
    let lit = |image: &RgbImage, at: (f64, f64)| {
        (-2..=2).any(|dy| {
            (-2..=2).any(|dx| {
                let (x, y) = ((at.0 as i32 + dx) as u32, (at.1 as i32 + dy) as u32);
                image.get_pixel(x, y).0[0] > 170
            })
        })
    };
    // The text's brightest pixels, well inside the round panel.
    let ink: Vec<(f64, f64)> = upright
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] > 195)
        .map(|(x, y, _)| (f64::from(x), f64::from(y)))
        .collect();
    assert!(ink.len() > 200, "the text shows: {}", ink.len());
    for degrees in [5, 90, 178, 270] {
        let turned = tapped(&scratch, &theme, 360, degrees).remove(0);
        let (sin, cos) = f64::from(degrees).to_radians().sin_cos();
        let found = ink
            .iter()
            .filter(|(x, y)| {
                let (dx, dy) = (x - 179.5, y - 179.5);
                let at = (179.5 + dx * cos - dy * sin, 179.5 + dx * sin + dy * cos);
                lit(&turned, at)
            })
            .count();
        assert!(
            found * 100 >= ink.len() * 98,
            "at {degrees} degrees {found} of {} text pixels are in place",
            ink.len()
        );
        let count = turned.pixels().filter(|p| p.0[0] > 170).count();
        let before = upright.pixels().filter(|p| p.0[0] > 170).count();
        assert!(
            count.abs_diff(before) * 5 < before,
            "the text is drawn once: {before} pixels upright, {count} at {degrees}"
        );
    }
}

#[test]
fn a_rotation_is_any_whole_degree_and_wraps() {
    assert_eq!(Rotation::from_degrees(0), Rotation::NONE);
    assert_eq!(Rotation::from_degrees(360), Rotation::NONE);
    assert_eq!(Rotation::from_degrees(-5), Rotation::from_degrees(355));
    assert_eq!(Rotation::from_degrees(178).degrees(), 178);
}

#[test]
fn an_arc_and_its_block_play_on_a_fan_at_any_angle() {
    let scratch = Scratch::new("arc");
    RgbImage::from_pixel(480, 480, image::Rgb([60, 60, 60]))
        .save(scratch.0.join("library/media/grey.png"))
        .unwrap();
    // A ring 48 px thick with a quarter open at the bottom, green on blue,
    // around a white block that is under a red one.
    let theme = scratch.theme(
        "grey.png",
        r#"[{"id":"1_a","type":"arc","children":{"dataSource":"cpuLayout_temperature","x":120,"y":120,"width":240,"height":240,"rotate":0,"strokeWidth":10,"gapDegree":90,"trailColor":"0,0,255,1","borderBgType":"single","borderBgColor":["0,255,0,1","0,0,0,1"]},"scale":[1.95,1.95]},
            {"id":"1_r","type":"block","children":{"x":215,"y":215,"width":50,"height":50,"backgroundColor":["255,0,0,1"]}},
            {"id":"1_w","type":"block","children":{"x":180,"y":180,"width":120,"height":120,"backgroundColor":["255,255,255,1"]}}]"#,
    );
    // Frames are sent at 80 % of the Theme's level, as the colours above.
    const GREY: [u8; 3] = [48, 48, 48];
    for degrees in [0, 5, 270] {
        let frame = tapped(&scratch, &theme, 360, degrees).remove(0);
        // `angle` clockwise from the Theme's top, `r` panel pixels out.
        let spot = |angle: f64, r: f64| {
            let (sin, cos) = (angle + f64::from(degrees)).to_radians().sin_cos();
            ((180.0 + r * sin) as u32, (180.0 - r * cos) as u32)
        };
        // 45 °C fills 45 % of 270 degrees from 225: to 346.5.
        assert_colour(&frame, spot(235.0, 158.0), GREEN);
        assert_colour(&frame, spot(340.0, 158.0), GREEN);
        assert_colour(&frame, spot(353.0, 158.0), BLUE);
        assert_colour(&frame, spot(125.0, 158.0), BLUE);
        assert_colour(&frame, spot(180.0, 158.0), GREY);
        assert_colour(&frame, spot(0.0, 100.0), GREY);
        assert_colour(&frame, spot(0.0, 35.0), WHITE);
        assert_colour(&frame, spot(0.0, 0.0), RED);
    }
}

/// Issue #61: Identify. The number replaces the Theme for a few seconds,
/// turned as the Theme is, and then the Theme is back.
#[test]
fn a_number_shows_upright_for_a_while_and_then_the_theme_returns() {
    let scratch = Scratch::new("number");
    let green = RgbImage::from_pixel(480, 480, image::Rgb([0, 255, 0]));
    green.save(scratch.0.join("library/media/a.png")).unwrap();
    let theme = scratch.theme("a.png", "[]");
    // The frames sent while a player of `settings` runs, and their second.
    let frames = |settings: Settings, pause: Option<TriggerAction>| {
        let lcd = square_lcd(360);
        let video = options(&scratch, 0);
        let scene = Scene::open(&theme, &scratch.library(), lcd.info(), &video, &mut fonts());
        let scene = scene.unwrap();
        let clock = FakeClock::starting_at(LocalTime::new(2026, 12, 12, 22, 0, 0));
        let mut player = Player::new(
            lcd,
            scene.renderer,
            scene.backdrop,
            FakeSensors::default(),
            clock,
        )
        .with_settings(settings);
        player.set_hold(pause);
        player
            .run(|c| c.monotonic() < Duration::from_secs(2))
            .unwrap();
        let info = square_lcd(360).info().clone();
        let two = number_picture(2, &info, &mut fonts());
        player.show_number(two, Duration::from_secs(3));
        player
            .run(|c| c.monotonic() < Duration::from_secs(8))
            .unwrap();
        let (lcd, _) = player.into_parts();
        let writes = lcd.into_transport().events.into_iter();
        let writes = writes.filter_map(|event| match event {
            aioscreen_lcd::fake::Event::Write(bytes) => Some(bytes),
            _ => None,
        });
        writes.collect::<Vec<_>>()
    };
    let picture = |bytes: &Vec<u8>| {
        let start = bytes.windows(2).position(|b| b == [0xFF, 0xD8])?;
        Some(image::load_from_memory(&bytes[start..]).unwrap().to_rgb8())
    };
    let is_theme = |p: &RgbImage| p.get_pixel(20, 20).0[1] > 150;

    let sent = frames(Settings::default(), None);
    let shown: Vec<RgbImage> = sent.iter().filter_map(picture).collect();
    let order: String = shown
        .iter()
        .map(|p| if is_theme(p) { 'T' } else { '2' })
        .collect();
    let mut runs: Vec<char> = order.chars().collect();
    runs.dedup();
    assert_eq!(runs, ['T', '2', 'T'], "{order}");
    let upright = shown.iter().find(|p| !is_theme(p)).unwrap();
    let ink = upright.pixels().filter(|p| p.0[0] > 100).count();
    assert!((4_000..40_000).contains(&ink), "a large digit: {ink}");

    // Turned with the picture: half a turn more is the same digit reversed.
    let half = Settings {
        rotation: Rotation::from_degrees(180),
        ..Settings::default()
    };
    let turned: Vec<RgbImage> = frames(half, None).iter().filter_map(picture).collect();
    let turned = turned.iter().find(|p| !is_theme(p)).unwrap();
    let back = image::imageops::rotate180(turned);
    let differs = |a: &RgbImage, b: &RgbImage| {
        let pairs = a.pixels().zip(b.pixels());
        pairs.filter(|(a, b)| a.0[0].abs_diff(b.0[0]) > 60).count()
    };
    assert!(differs(upright, &back) < 200);
    assert!(differs(upright, turned) > 2_000);

    // An LCD that is off lights up for it and goes off again.
    let sent = frames(Settings::default(), Some(TriggerAction::LcdOff));
    let off = encode_command(Wire::LcdOff, &[0, 0]);
    let numbers = sent
        .iter()
        .rposition(|b| picture(b).is_some_and(|p| !is_theme(&p)));
    let offs: Vec<usize> = (0..sent.len()).filter(|i| sent[*i] == off).collect();
    assert_eq!(offs.len(), 2, "off before and after");
    let number = numbers.unwrap();
    assert!(offs[0] < number && number < offs[1]);
    let light = encode_command(Wire::SetBacklight, &[100]);
    assert!(sent[offs[0]..number].contains(&light));
}

/// A build nobody waits for any more ends, so nudging the rotation of a video
/// leaves no queue of caches being built.
#[test]
fn a_frame_cache_build_ends_when_it_is_no_longer_wanted() {
    let scratch = Scratch::new("dropped");
    let clip = scratch.0.join("library/media/a.mp4");
    let made = Command::new(ffmpeg())
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=480x480:r=30:d=120",
        ])
        .args(["-c:v", "mpeg4", "-q:v", "5"])
        .arg(&clip)
        .status();
    assert!(made.unwrap().success());
    let theme = scratch.theme("a.mp4", "[]");
    let lcd = square_lcd(360);
    let (tx, rx) = std::sync::mpsc::channel();
    let began = std::time::Instant::now();
    let build = Scene::prepare_off_thread(
        &theme,
        &scratch.library(),
        lcd.info(),
        options(&scratch, 5),
        move || tx.send(()).unwrap(),
    );
    drop(build);
    rx.recv_timeout(Duration::from_secs(20)).expect("it ended");
    println!("ended after {:?}", began.elapsed());
    let caches = fs::read_dir(scratch.0.join("cache")).into_iter().flatten();
    assert_eq!(caches.count(), 0, "nothing is left of it");
}
