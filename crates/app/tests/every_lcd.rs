//! Integration (issue #59): the engine plays the AIO LCD and three fan LCDs
//! at once, on a made-up PC whose ports the tests plug, hold and pull.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aioscreen_lcd::protocol::{encode_command, Command as Wire};
use aioscreen_lcd::{Lcd, LcdError, Transport};
use aioscreen_player::import::{self, VendorFolders};
use aioscreen_player::{LiveSensors, PlaybackState, Reader, Readings};
use aioscreen_theme::Library;
use aioscreenlite::engine::{Command, Engine, FanPorts, FanStatus, Hardware, NewFans, Options};
use aioscreenlite::takeover;
use image::{Rgb, RgbImage};

mod common;
use common::Scratch;

const AIO: &str = "A10000000001";
const FAN_1: &str = "FA0000000001";
const FAN_2: &str = "FA0000000002";
const FAN_3: &str = "FA0000000003";
const FANS: [&str; 3] = [FAN_1, FAN_2, FAN_3];

/// Every Trigger kept, so nothing on the test machine pauses the player.
const KEEP_ALL: &str = r#"
theme = "1796304118000_77aM"
[triggers]
focused = "keep"
maximized = "keep"
fullscreen = "keep"
audio = "keep"
display_asleep = "keep"
"#;

/// A made-up LCD, and what the driver did to it.
#[derive(Default)]
struct Panel {
    /// The port it is plugged into.
    port: Option<String>,
    /// Counts plugs: a transport of an earlier one is dead.
    plugged: usize,
    /// Another program holds the port.
    held: bool,
    /// Our driver has the port open.
    open: bool,
    /// Writes never return.
    wedged: bool,
    opens: usize,
    frames: usize,
    /// The frames that were not the one before sent again.
    pictures: usize,
    last_frame: Vec<u8>,
    off: bool,
}

/// The made-up PC: its LCDs by uid.
#[derive(Clone, Default)]
struct Pc(Arc<Mutex<BTreeMap<String, Panel>>>);

impl Pc {
    /// The AIO LCD on COM4 and the fans on COM5, COM6 and COM7.
    fn with_four_lcds() -> Self {
        let pc = Self::default();
        for (i, uid) in [AIO, FAN_1, FAN_2, FAN_3].iter().enumerate() {
            pc.plug(uid, &format!("COM{}", 4 + i));
        }
        pc
    }

    fn on<R>(&self, uid: &str, f: impl FnOnce(&mut Panel) -> R) -> R {
        f(self.0.lock().unwrap().entry(uid.to_owned()).or_default())
    }

    fn plug(&self, uid: &str, port: &str) {
        self.on(uid, |p| {
            p.port = Some(port.to_owned());
            p.plugged += 1;
        });
    }

    fn unplug(&self, uid: &str) {
        self.on(uid, |p| {
            p.port = None;
            p.plugged += 1;
        });
    }

    fn frames(&self, uid: &str) -> usize {
        self.on(uid, |p| p.frames)
    }

    /// The colour at the middle of each quarter of the last frame: top left,
    /// top right, bottom left, bottom right.
    fn quarters(&self, uid: &str) -> [[u8; 3]; 4] {
        let sent = self.on(uid, |p| p.last_frame.clone());
        let start = sent.windows(2).position(|b| b == [0xFF, 0xD8]).unwrap();
        let picture = image::load_from_memory(&sent[start..]).unwrap().to_rgb8();
        let (w, h) = picture.dimensions();
        [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| picture.get_pixel(x * w / 4, y * h / 4).0)
    }

    fn open(&self, uid: &str) -> Result<Lcd<Wired>, LcdError> {
        let plugged = self.on(uid, |p| {
            p.opens += 1;
            match &p.port {
                None => Err(LcdError::NotFound),
                Some(port) if p.held || p.open => Err(LcdError::PortBusy(port.clone())),
                Some(_) => {
                    p.open = true;
                    p.off = false;
                    Ok(p.plugged)
                }
            }
        })?;
        let info = if uid == AIO {
            r#""width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0","region":"lm_v1""#
        } else {
            r#""width":360,"height":360,"angle":180,"model":"TXW818-ST7716-1.5inch-hor","version":"3.2","region":"fanCoolDevice_v4""#
        };
        let json = format!(r#"{{"data":{{"uid":"{uid}",{info}}}}}"#);
        Lcd::connect(Wired {
            pc: self.clone(),
            uid: uid.to_owned(),
            plugged,
            reply: Some(encode_command(Wire::GetDeviceInfo, json.as_bytes())),
        })
    }

    fn hardware(&self) -> Hardware<Wired> {
        let aio = self.clone();
        Hardware {
            aio: Box::new(move || aio.open(AIO)),
            fans: Some(Arc::new(self.clone())),
            sensors: Box::new(|| LiveSensors::from_readers(Vec::new())),
        }
    }
}

impl FanPorts<Wired> for Pc {
    fn list(&self) -> Vec<String> {
        let panels = self.0.lock().unwrap();
        let fans = panels.iter().filter(|(uid, _)| *uid != AIO);
        fans.filter_map(|(_, p)| p.port.clone()).collect()
    }

    fn open(&self, port: &str) -> Result<Lcd<Wired>, LcdError> {
        let uid = {
            let panels = self.0.lock().unwrap();
            let on_port = panels.iter().find(|(_, p)| p.port.as_deref() == Some(port));
            on_port.map(|(uid, _)| uid.clone())
        };
        Pc::open(self, &uid.ok_or(LcdError::NotFound)?)
    }
}

/// The open port of a [`Panel`].
struct Wired {
    pc: Pc,
    uid: String,
    plugged: usize,
    reply: Option<Vec<u8>>,
}

impl Transport for Wired {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        while self.pc.on(&self.uid, |p| p.wedged) {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.pc.on(&self.uid, |p| {
            if p.plugged != self.plugged {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            if bytes.len() > 500 {
                p.frames += 1;
                p.pictures += usize::from(p.last_frame != bytes);
                p.last_frame = bytes.to_vec();
                p.off = false;
            } else if bytes == encode_command(Wire::LcdOff, &[0, 0]) {
                p.off = true;
            }
            Ok(())
        })
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let reply = self.reply.take().ok_or(io::ErrorKind::TimedOut)?;
        buf[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }

    fn pause(&mut self, _: Duration) {}
}

impl Drop for Wired {
    fn drop(&mut self) {
        self.pc.on(&self.uid, |p| p.open = false);
    }
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];

/// The fixture Themes, plus two square ones: "SOLID" is green, and "QUARTERS"
/// red, green, blue and white from the top left on.
fn library(dir: &Path) -> Library {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../player/tests/fixtures/library");
    let root = dir.join("library");
    for sub in ["themes", "media/image"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
        for entry in std::fs::read_dir(fixtures.join(sub)).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), root.join(sub).join(entry.file_name())).unwrap();
        }
    }
    let quarters = |x, y| match (x < 240, y < 240) {
        (true, true) => Rgb(RED),
        (false, true) => Rgb(GREEN),
        (true, false) => Rgb(BLUE),
        (false, false) => Rgb(WHITE),
    };
    for (id, picture) in [
        ("SOLID", RgbImage::from_pixel(480, 480, Rgb(GREEN))),
        ("QUARTERS", RgbImage::from_fn(480, 480, quarters)),
    ] {
        picture.save(root.join(format!("media/{id}.png"))).unwrap();
        let json = format!(
            r#"{{"deviceWidth":480,"deviceHeight":480,"id":"{id}","label":"{id}","bgConfig":{{}},"bgMedia":["media/{id}.png"],"children":[]}}"#
        );
        std::fs::write(root.join(format!("themes/1_480_480_{id}.json")), json).unwrap();
    }
    Library::new(root)
}

/// [`KEEP_ALL`] and a `[[lcd]]` table for each of `uids`.
fn playing(uids: &[&str]) -> String {
    uids.iter().fold(KEEP_ALL.to_owned(), |text, uid| {
        format!("{text}[[lcd]]\nuid = \"{uid}\"\ntheme = \"SOLID\"\n")
    })
}

fn start(name: &str, settings: &str, hardware: Hardware<Wired>) -> (Scratch, Engine) {
    let dir = Scratch::new(&format!("aioscreenlite-every-{name}"));
    std::fs::write(dir.join("settings.toml"), settings).unwrap();
    let options = Options {
        library: library(&dir),
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap: Some(dir.join("tap")),
        diag_pipe: None,
        test_signals: true,
        preview_file: None,
        copying: false,
    };
    let engine = Engine::start_on(hardware, options, || {});
    (dir, engine)
}

fn save(dir: &Scratch, engine: &Engine, settings: &str) {
    std::fs::write(dir.join("settings.toml"), settings).unwrap();
    engine.send(Command::SettingsSaved);
}

/// Waits for `done`; the time it took.
fn within(seconds: u64, what: &str, done: impl Fn() -> bool) -> Duration {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(seconds), "not {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
    began.elapsed()
}

fn all_play(pc: &Pc, uids: &[&str]) {
    let before: Vec<usize> = uids.iter().map(|uid| pc.frames(uid)).collect();
    within(15, "every LCD playing", || {
        let mut each = uids.iter().zip(&before);
        each.all(|(uid, before)| pc.frames(uid) > before + 1)
    });
}

fn fan(engine: &Engine, uid: &str) -> FanStatus {
    let fans = engine.status().fans;
    let found = fans.into_iter().find(|fan| fan.uid == uid);
    found.expect("the fan is listed")
}

#[test]
fn a_fan_without_a_table_is_never_opened_until_it_has_one() {
    let pc = Pc::with_four_lcds();
    let (dir, engine) = start("no-table", KEEP_ALL, pc.hardware());
    all_play(&pc, &[AIO]);
    engine.send(Command::SettingsSaved);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(FANS.map(|uid| pc.on(uid, |p| p.opens)), [0, 0, 0]);
    assert_eq!(engine.status().fans, []);

    // A table for the AIO LCD alone is no reason to open a fan either.
    save(
        &dir,
        &engine,
        &playing(&[AIO]).replace("SOLID", "1796304118000_77aM"),
    );
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(FANS.map(|uid| pc.on(uid, |p| p.opens)), [0, 0, 0]);

    save(&dir, &engine, &playing(&[FAN_2]));
    all_play(&pc, &[AIO, FAN_2]);
    // The others were asked who they are, once, and left alone.
    std::thread::sleep(Duration::from_millis(2500));
    for uid in [FAN_1, FAN_3] {
        let (opens, frames, open) = pc.on(uid, |p| (p.opens, p.frames, p.open));
        assert!(
            opens <= 1 && frames == 0 && !open,
            "{uid}: {opens} {frames}"
        );
    }

    // The listed fan and one that is not trade ports in a moment.
    let port = |uid| pc.on(uid, |p| p.port.clone()).unwrap();
    let (listed, other) = (port(FAN_2), port(FAN_1));
    pc.plug(FAN_1, &listed);
    pc.plug(FAN_2, &other);
    all_play(&pc, &[AIO, FAN_2]);
    assert_eq!(pc.frames(FAN_1), 0);
    engine.quit();
}

#[test]
fn every_lcd_plays_its_own_theme_rotation_and_brightness() {
    let pc = Pc::with_four_lcds();
    let settings = format!(
        "{KEEP_ALL}
[[lcd]]
uid = \"{FAN_1}\"
theme = \"SOLID\"
brightness = 50
[[lcd]]
uid = \"{FAN_2}\"
theme = \"QUARTERS\"
[[lcd]]
uid = \"{FAN_3}\"
theme = \"QUARTERS\"
rotation = 90
"
    );
    let (dir, engine) = start("own", &settings, pc.hardware());
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12);
    let shows = |uid: &str, level: u8, wanted: [[u8; 3]; 4]| {
        let seen = pc.quarters(uid);
        let wanted = wanted.map(|c| c.map(|v| (u32::from(v) * u32::from(level) / 255) as u8));
        seen.iter().zip(wanted).all(|(s, w)| near(*s, w))
    };
    // Full brightness is 0.8 of the picture. A fan reports 180 degrees, so
    // its frames are sent upside down.
    assert!(shows(FAN_1, 102, [GREEN; 4]), "{:?}", pc.quarters(FAN_1));
    let upright = [WHITE, BLUE, GREEN, RED];
    assert!(shows(FAN_2, 204, upright), "{:?}", pc.quarters(FAN_2));
    let turned = [GREEN, WHITE, RED, BLUE];
    assert!(shows(FAN_3, 204, turned), "{:?}", pc.quarters(FAN_3));

    let status = engine.status();
    assert_eq!(status.theme_id, "1796304118000_77aM");
    assert!(status.connected);
    let listed: Vec<_> = status.fans.iter().map(|f| f.uid.as_str()).collect();
    assert_eq!(listed, FANS, "in the file's order");
    let third = fan(&engine, FAN_3);
    assert!(third.connected);
    assert_eq!(third.theme_id, "QUARTERS");
    assert_eq!(third.state, Some(PlaybackState::Playing));
    assert_eq!(third.device.unwrap().uid, FAN_3);

    // Frame Tap keeps a fan's frames apart from the AIO LCD's.
    let tapped = |folder: &str| {
        let files = std::fs::read_dir(dir.join("tap").join(folder)).unwrap();
        let mut names = files.map(|file| file.unwrap().path());
        let jpeg = names.find(|path| path.extension().is_some_and(|e| e == "jpg"));
        image::image_dimensions(jpeg.unwrap()).unwrap()
    };
    assert_eq!((tapped(""), tapped(FAN_1)), ((540, 1200), (360, 360)));

    // A save applies live, to the LCD it is for.
    let aio = pc.quarters(AIO);
    save(
        &dir,
        &engine,
        &settings.replace("rotation = 90", "rotation = 180\nbrightness = 25"),
    );
    within(5, "turned and dimmed", || {
        shows(FAN_3, 51, [RED, GREEN, BLUE, WHITE])
    });
    assert!(shows(FAN_2, 204, upright) && shows(FAN_1, 102, [GREEN; 4]));
    assert_eq!(pc.quarters(AIO), aio);
    engine.quit();
}

#[test]
fn an_unplugged_fan_leaves_the_others_playing_and_resumes_on_another_port() {
    let pc = Pc::with_four_lcds();
    let (_dir, engine) = start("unplug", &playing(&FANS), pc.hardware());
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    let opens = [AIO, FAN_1, FAN_3].map(|uid| pc.on(uid, |p| p.opens));

    pc.unplug(FAN_2);
    within(5, "shown as disconnected", || {
        !fan(&engine, FAN_2).connected
    });
    all_play(&pc, &[AIO, FAN_1, FAN_3]);
    let stopped_at = pc.frames(FAN_2);
    pc.plug(FAN_2, "COM11");
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    assert!(fan(&engine, FAN_2).connected);
    assert!(pc.frames(FAN_2) > stopped_at);

    // Two at once, each back on the other's port.
    pc.unplug(FAN_2);
    pc.unplug(FAN_3);
    within(5, "both disconnected", || {
        !fan(&engine, FAN_2).connected && !fan(&engine, FAN_3).connected
    });
    pc.plug(FAN_2, "COM7");
    pc.plug(FAN_3, "COM11");
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    assert_eq!(
        [AIO, FAN_1].map(|uid| pc.on(uid, |p| p.opens)),
        opens[..2],
        "the LCDs still playing were never touched"
    );

    // The AIO LCD is no different.
    pc.unplug(AIO);
    all_play(&pc, &FANS);
    pc.plug(AIO, "COM4");
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    engine.quit();
}

#[test]
fn fans_play_while_the_aio_lcd_is_missing() {
    let pc = Pc::with_four_lcds();
    pc.unplug(AIO);
    let (_dir, engine) = start("no-aio", &playing(&FANS), pc.hardware());
    all_play(&pc, &FANS);
    assert!(!engine.status().connected);
    pc.plug(AIO, "COM4");
    all_play(&pc, &[AIO]);
    engine.quit();
}

#[test]
fn a_port_another_program_holds_is_asked_seldom_and_delays_nobody() {
    let pc = Pc::with_four_lcds();
    pc.on(FAN_1, |p| p.held = true);
    let (_dir, engine) = start("held", &playing(&FANS), pc.hardware());
    let took = within(10, "playing", || pc.frames(AIO) > 0 && pc.frames(FAN_2) > 0);
    assert!(took < Duration::from_secs(6), "took {took:?}");
    std::thread::sleep(Duration::from_secs(5));
    assert!(pc.on(FAN_1, |p| p.opens) <= 2, "it is not fought over");
    let note = fan(&engine, FAN_1).note.expect("the fan says why it waits");
    assert!(note.contains("in use"), "{note}");
    assert_eq!(engine.status().note, None, "the tray stays quiet");
    pc.on(FAN_1, |p| p.held = false);
    all_play(&pc, &[FAN_1]);
    assert_eq!(fan(&engine, FAN_1).note, None);
    engine.quit();
}

#[test]
fn a_fan_that_hangs_stalls_no_other_lcd() {
    let pc = Pc::with_four_lcds();
    let (_dir, engine) = start("hang", &playing(&FANS), pc.hardware());
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    pc.on(FAN_1, |p| p.wedged = true);
    // One more fan is lost and found while the first hangs.
    pc.unplug(FAN_2);
    within(5, "disconnected", || !fan(&engine, FAN_2).connected);
    pc.plug(FAN_2, "COM6");
    let stuck = pc.frames(FAN_1);
    all_play(&pc, &[AIO, FAN_2, FAN_3]);
    assert!(pc.frames(FAN_1) <= stuck + 1);
    pc.on(FAN_1, |p| p.wedged = false);
    engine.quit();
}

#[test]
fn a_fan_whose_table_is_removed_goes_dark_and_its_port_is_free() {
    let pc = Pc::with_four_lcds();
    let (dir, engine) = start("removed", &playing(&FANS), pc.hardware());
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    save(&dir, &engine, &playing(&[FAN_1, FAN_3]));
    within(5, "off and closed", || pc.on(FAN_2, |p| p.off && !p.open));
    assert_eq!(engine.status().fans.len(), 2);
    all_play(&pc, &[AIO, FAN_1, FAN_3]);
    save(&dir, &engine, &playing(&FANS));
    all_play(&pc, &[FAN_2]);
    engine.quit();
}

/// Tells every signal window of this process that the display sleeps or
/// wakes, as `testwin --post-display` does.
fn display_asleep(asleep: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, PostMessageW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let class = wide(aioscreen_player::WINDOW_CLASS);
    let title = wide(&aioscreen_player::window_title(std::process::id()));
    let mut window = std::ptr::null_mut();
    loop {
        // SAFETY: both strings are NUL-terminated and outlive the calls.
        window =
            unsafe { FindWindowExW(std::ptr::null_mut(), window, class.as_ptr(), title.as_ptr()) };
        if window.is_null() {
            return;
        }
        let asleep = usize::from(asleep);
        unsafe { PostMessageW(window, aioscreen_player::WM_SIMULATE_DISPLAY, asleep, 0) };
    }
}

#[test]
fn triggers_pause_and_quit_reach_every_lcd() {
    let pc = Pc::with_four_lcds();
    let all = [AIO, FAN_1, FAN_2, FAN_3];
    let settings =
        playing(&FANS).replace("display_asleep = \"keep\"", "display_asleep = \"lcd-off\"");
    let (_dir, engine) = start("triggers", &settings, pc.hardware());
    // The real monitors may be asleep: say they are not.
    within(15, "every LCD playing", || {
        display_asleep(false);
        std::thread::sleep(Duration::from_millis(100));
        all.iter().all(|uid| pc.frames(uid) > 1)
    });
    let states = || {
        let status = engine.status();
        let mut states: Vec<_> = status.fans.iter().map(|f| f.state).collect();
        states.push(status.state);
        states
    };
    let all_are = |state| states().iter().all(|s| *s == Some(state));

    assert!(engine.toggle_hold());
    within(3, "all paused", || all_are(PlaybackState::Paused));
    assert!(!engine.toggle_hold());
    within(3, "all playing", || all_are(PlaybackState::Playing));

    display_asleep(true);
    within(5, "all off", || all.iter().all(|uid| pc.on(uid, |p| p.off)));
    assert!(all_are(PlaybackState::LcdOff));
    display_asleep(false);
    within(5, "all lit", || {
        all.iter().all(|uid| pc.on(uid, |p| !p.off))
    });

    engine.quit();
    for uid in all {
        assert!(pc.on(uid, |p| p.off && !p.open), "{uid} is on after Quit");
    }
}

#[test]
fn four_lcds_take_one_set_of_samples() {
    struct Counting(Arc<AtomicUsize>);
    impl Reader for Counting {
        fn sample(&mut self, _: &mut Readings) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let pc = Pc::with_four_lcds();
    let taken = Arc::new(AtomicUsize::new(0));
    let reader = Counting(Arc::clone(&taken));
    let hardware = Hardware {
        sensors: Box::new(move || LiveSensors::from_readers(vec![Box::new(reader)])),
        ..pc.hardware()
    };
    // The fans start apart, so that the players do not tick in step.
    let (dir, engine) = start("samples", &playing(&FANS[..1]), hardware);
    for started in 1..=3 {
        save(&dir, &engine, &playing(&FANS[..started]));
        all_play(&pc, &FANS[..started]);
        std::thread::sleep(Duration::from_millis(250));
    }
    let before = taken.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_secs(4));
    let samples = taken.load(Ordering::SeqCst) - before;
    // Once per LCD would be 16.
    assert!((3..=6).contains(&samples), "{samples} samples in 4 s");
    engine.quit();
}

/// Not a check but a measurement, for the numbers in ADR 0006: a video of its
/// own on the AIO LCD and on the first `FANS` fans (0 to 3), for `SECONDS`.
/// The made-up LCDs leave out the USB writes.
///
/// `FANS=3 cargo test --release -p aioscreenlite --test every_lcd -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn cost() {
    let env = |name: &str, or: u64| std::env::var(name).map_or(or, |v| v.parse().unwrap());
    let (fans, seconds) = (env("FANS", 3) as usize, env("SECONDS", 60));
    let pc = Pc::with_four_lcds();
    let dir = Scratch::new("aioscreenlite-cost");
    let library = library(&dir);
    let ffmpeg = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("ffmpeg.exe"))
        .find(|path| path.is_file())
        .expect("ffmpeg is on PATH");
    let clip = |name: &str, size: &str, hue: usize| {
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=s={size}:r=30:d=10,hue=h={}", hue * 80))
            .args(["-c:v", "mpeg4", "-q:v", "2"])
            .arg(library.root().join("media").join(name))
            .status();
        assert!(made.unwrap().success());
    };
    std::fs::create_dir_all(library.root().join("media/video")).unwrap();
    clip("video/aio.mp4", "1200x540", 0);
    let aio = library.root().join("themes/22_2400_1080_Yamamoto.json");
    let text = std::fs::read_to_string(&aio).unwrap();
    let video = "media/video/ht_937d769f7b95bf9e9ff65e18e4f30b60.mp4";
    let text = text.replace(video, "media/video/aio.mp4");
    std::fs::write(&aio, text).unwrap();
    let mut settings = KEEP_ALL.replace("1796304118000_77aM", "1794659909000_H2eY");
    for (n, uid) in FANS.iter().enumerate().take(fans) {
        clip(&format!("{n}.mp4"), "480x480", n + 1);
        let path = library.root().join(format!("themes/1_480_480_F{n}.json"));
        let json = format!(
            r#"{{"aioscreenlite":{{}},"deviceWidth":480,"deviceHeight":480,"id":"F{n}","label":"F{n}","bgConfig":{{}},"bgMedia":["media/{n}.mp4"],"children":[]}}"#
        );
        std::fs::write(&path, json).unwrap();
        let mut theme = aioscreen_theme::ThemeDocument::open(&path).unwrap();
        for (source, y) in [
            ("cpuLayout_temperature", 100.0),
            ("graphics_temperature", 300.0),
        ] {
            let reading = aioscreen_theme::NewItem::Reading(source.into());
            theme.add(reading, 150.0, y).unwrap();
        }
        theme.save().unwrap();
        settings += &format!("[[lcd]]\nuid = \"{uid}\"\ntheme = \"F{n}\"\nrotation = 5\n");
    }
    std::fs::write(dir.join("settings.toml"), settings).unwrap();
    let options = Options {
        library,
        settings_path: dir.join("settings.toml"),
        cache_root: dir.join("cache"),
        ffmpeg: Some(ffmpeg),
        tap: None,
        diag_pipe: None,
        test_signals: false,
        preview_file: None,
        copying: false,
    };
    let hardware = Hardware {
        sensors: Box::new(LiveSensors::start),
        ..pc.hardware()
    };
    let engine = Engine::start_on(hardware, options, || {});
    let playing = [AIO, FAN_1, FAN_2, FAN_3];
    let playing = &playing[..=fans];
    within(120, "every video playing", || {
        playing.iter().all(|uid| pc.frames(uid) > 60)
    });
    assert_eq!(engine.status().theme_label, "Yamamoto", "not a fallback");
    let frames = || {
        let counts = |uid: &&str| pc.on(uid, |p| (p.pictures, p.frames));
        playing.iter().map(counts).collect::<Vec<_>>()
    };
    let (before, cpu, began) = (frames(), usage().0, Instant::now());
    std::thread::sleep(Duration::from_secs(seconds));
    let took = began.elapsed().as_secs_f64();
    let (cpu, private, working) = (usage().0 - cpu, usage().1, usage().2);
    let cores = std::thread::available_parallelism().unwrap().get() as f64;
    let rate = |now: usize, then: usize| (now - then) as f64 / took;
    let fps: Vec<_> = frames()
        .into_iter()
        .zip(before)
        .map(|(now, then)| format!("{:.1}/{:.1}", rate(now.0, then.0), rate(now.1, then.1)))
        .collect();
    println!(
        "fans={fans} cpu={:.2}% private={private:.1}MB working_set={working:.1}MB pictures/writes per second={}",
        cpu / took / cores * 100.0,
        fps.join(",")
    );
    engine.quit();
}

/// This process's CPU seconds, private memory and working set in MB.
fn usage() -> (f64, f64, f64) {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // SAFETY: plain data, filled in by calls given its size.
    unsafe {
        let (mut created, mut ended): (FILETIME, FILETIME) = std::mem::zeroed();
        let (mut kernel, mut user): (FILETIME, FILETIME) = std::mem::zeroed();
        let process = GetCurrentProcess();
        GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user);
        let mut memory: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        K32GetProcessMemoryInfo(process, &mut memory, size);
        let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
        (
            (ticks(kernel) + ticks(user)) as f64 / 1e7,
            mb(memory.PagefileUsage),
            mb(memory.WorkingSetSize),
        )
    }
}

/// The two vendor apps' data folders, with JLD playing on all three fans.
fn fill_vendor_folders(dir: &Path, folders: &VendorFolders) {
    // The made-up library, split as the two apps would hold it: the square
    // Themes are JLD's.
    let all = library(dir);
    std::fs::rename(all.root(), &folders.vendor_app).unwrap();
    std::fs::create_dir_all(folders.jld.join("themes")).unwrap();
    std::fs::create_dir_all(folders.jld.join("media")).unwrap();
    for id in ["SOLID", "QUARTERS"] {
        for file in [
            format!("themes/1_480_480_{id}.json"),
            format!("media/{id}.png"),
        ] {
            std::fs::rename(folders.vendor_app.join(&file), folders.jld.join(&file)).unwrap();
        }
    }
    let device = |uid: &str, theme: &str, rotate: i32| {
        format!(
            r#""{uid}":{{"uid":"{uid}","themeId":"{theme}","rotate":{rotate},"brightness":100,"deviceId":"USB\\VID_33C3&PID_7792\\1"}}"#
        )
    };
    let devices = [
        device(FAN_1, "SOLID", 0),
        device(FAN_2, "QUARTERS", 0),
        device(FAN_3, "QUARTERS", 90),
    ];
    let config = serde_json::json!({ "deviceConfig": format!("{{{}}}", devices.join(",")) });
    std::fs::write(folders.jld.join("config.json"), config.to_string()).unwrap();
}

/// Issue #60: after the import, all four LCDs play with both vendor apps' data
/// folders renamed away.
#[test]
fn four_lcds_play_what_was_imported_with_both_vendor_folders_gone() {
    let dir = Scratch::new("aioscreenlite-every-imported");
    let folders = VendorFolders {
        vendor_app: dir.join("LOVINGCOOL_MONITOR_INTERNAL"),
        jld: dir.join("Jungle_Leopard_Display"),
    };
    fill_vendor_folders(&dir, &folders);

    let settings_path = dir.join("settings.toml");
    std::fs::write(&settings_path, KEEP_ALL).unwrap();
    let ours = import::library_beside(&settings_path);
    import::run(&folders, &ours, Some(&settings_path), &mut |_| {}).unwrap();
    for folder in [&folders.vendor_app, &folders.jld] {
        std::fs::rename(folder, folder.with_extension("gone")).unwrap();
    }

    let pc = Pc::with_four_lcds();
    let options = Options {
        library: ours,
        settings_path,
        cache_root: dir.join("cache"),
        ffmpeg: None,
        tap: None,
        diag_pipe: None,
        test_signals: true,
        preview_file: None,
        copying: false,
    };
    let engine = Engine::start_on(pc.hardware(), options, || {});
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    assert_eq!(engine.status().theme_id, "1796304118000_77aM");
    let themes = [FAN_1, FAN_2, FAN_3].map(|uid| fan(&engine, uid).theme_id);
    assert_eq!(themes, ["SOLID", "QUARTERS", "QUARTERS"]);
    engine.quit();
}

fn look(engine: &Engine) -> NewFans {
    let answer = engine.look_for_fans();
    let mut found = answer.recv_timeout(Duration::from_secs(5)).unwrap();
    found.uids.sort();
    found
}

/// Issue #61: a fan with no table is found when the user asks, and not before.
#[test]
fn new_fans_are_counted_without_opening_them_and_named_when_asked() {
    let pc = Pc::with_four_lcds();
    let (dir, engine) = start("look", &playing(&[FAN_2]), pc.hardware());
    all_play(&pc, &[AIO, FAN_2]);
    within(5, "counted", || engine.new_fans() == 2);
    assert_eq!(look(&engine).uids, [FAN_1, FAN_3]);
    let left = [FAN_1, FAN_3].map(|uid| pc.on(uid, |p| (p.open, p.frames)));
    assert_eq!(left, [(false, 0); 2], "asked, not taken");

    // Another program took one since.
    pc.on(FAN_3, |p| p.held = true);
    let found = look(&engine);
    assert_eq!((found.uids.len(), found.held), (1, vec!["COM7".to_owned()]));
    pc.on(FAN_3, |p| p.held = false);

    // A listed fan is gone and a new one is there: it is still a new one.
    save(&dir, &engine, &playing(&[FAN_1, FAN_2]));
    all_play(&pc, &[FAN_1, FAN_2]);
    pc.unplug(FAN_1);
    // FAN_3 was held a moment ago, so its port is left alone for 10 s
    // (`RETRY_HELD`) before it is asked again.
    within(20, "one new fan", || {
        !fan(&engine, FAN_1).connected && engine.new_fans() == 1
    });
    engine.quit();

    let pc = Pc::with_four_lcds();
    let (_dir, engine) = start("count", KEEP_ALL, pc.hardware());
    all_play(&pc, &[AIO]);
    assert_eq!(engine.new_fans(), 3);
    assert_eq!(FANS.map(|uid| pc.on(uid, |p| p.opens)), [0, 0, 0]);
    engine.quit();
}

#[test]
fn identify_shows_each_fan_its_number_and_then_its_theme() {
    let pc = Pc::with_four_lcds();
    let (_dir, engine) = start("identify", &playing(&FANS), pc.hardware());
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    let aio = pc.quarters(AIO);
    let is_theme = |uid: &str| pc.quarters(uid).iter().all(|c| c[1] > 150 && c[0] < 60);
    assert!(FANS.iter().all(|uid| is_theme(uid)));
    engine.identify();
    // The first number waits for a debug build to scan the fonts.
    within(20, "numbers", || FANS.iter().all(|uid| !is_theme(uid)));
    let shown = FANS.map(|uid| pc.on(uid, |p| p.last_frame.clone()));
    assert!(shown[0] != shown[1] && shown[1] != shown[2] && shown[0] != shown[2]);
    assert_eq!(pc.quarters(AIO), aio, "the AIO LCD needs none");
    let took = within(8, "Themes", || FANS.iter().all(|uid| is_theme(uid)));
    assert!(took > Duration::from_secs(3), "time to look: {took:?}");
    engine.quit();
}

/// Issue #61: what the gallery shows for a fan, also one never connected.
#[test]
fn each_fan_lists_the_themes_that_fit_it_and_keeps_them_when_it_is_gone() {
    let pc = Pc::with_four_lcds();
    pc.unplug(FAN_3);
    let (_dir, engine) = start("themes", &playing(&[FAN_1, FAN_3]), pc.hardware());
    all_play(&pc, &[AIO, FAN_1]);
    let ids =
        |uid: &str| -> Vec<String> { fan(&engine, uid).themes.into_iter().map(|t| t.id).collect() };
    let fits = ["QUARTERS", "SOLID"];
    let sorted = |uid: &str| {
        let mut ids = ids(uid);
        ids.sort();
        ids
    };
    assert_eq!(sorted(FAN_1), fits);
    assert_eq!(sorted(FAN_3), fits);
    assert!(!fan(&engine, FAN_3).connected);
    let aio = engine.status().themes;
    assert!(!aio.is_empty() && aio.iter().all(|t| !fits.contains(&t.id.as_str())));
    pc.unplug(FAN_1);
    within(5, "disconnected", || !fan(&engine, FAN_1).connected);
    assert_eq!(sorted(FAN_1), fits);
    engine.quit();
}

/// Issue #61: the click that takes the fans over from JLD.
#[test]
fn taking_the_fans_over_waits_for_jld_to_let_go_and_brings_its_settings() {
    let pc = Pc::with_four_lcds();
    for uid in FANS {
        pc.on(uid, |p| p.held = true);
    }
    let (dir, engine) = start("take-over", KEEP_ALL, pc.hardware());
    let folders = VendorFolders {
        vendor_app: dir.join("LOVINGCOOL_MONITOR_INTERNAL"),
        jld: dir.join("Jungle_Leopard_Display"),
    };
    // The engine keeps a library with neither fan Theme in it.
    let made = dir.join("vendor");
    std::fs::create_dir_all(&made).unwrap();
    fill_vendor_folders(&made, &folders);
    let ours = Library::new(dir.join("library"));
    for id in ["SOLID", "QUARTERS"] {
        std::fs::remove_file(ours.theme_file(id).unwrap()).unwrap();
    }
    all_play(&pc, &[AIO]);
    let settings = dir.join("settings.toml");
    let take = || takeover::run(&engine.look_for_fans(), Some(&folders), &ours, &settings);

    let refused = take().unwrap_err();
    assert!(refused.contains("Jungle Leopard Display"), "{refused}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), KEEP_ALL);
    assert!(ours.theme_file("SOLID").is_err(), "nothing was copied");

    for uid in FANS {
        pc.on(uid, |p| p.held = false);
    }
    take().unwrap();
    engine.send(Command::SettingsSaved);
    all_play(&pc, &[AIO, FAN_1, FAN_2, FAN_3]);
    let themes = FANS.map(|uid| fan(&engine, uid).theme_id);
    assert_eq!(themes, ["SOLID", "QUARTERS", "QUARTERS"]);
    assert_eq!(engine.new_fans(), 0);
    assert!(take().is_err_and(|why| why.contains("No new fan")));
    engine.quit();
}

/// Without JLD, a new fan plays the first Theme that fits.
#[test]
fn a_new_fan_is_added_without_jld() {
    let pc = Pc::with_four_lcds();
    let (dir, engine) = start("add", &playing(&[FAN_2]), pc.hardware());
    all_play(&pc, &[AIO, FAN_2]);
    let ours = Library::new(dir.join("library"));
    let settings = dir.join("settings.toml");
    takeover::run(&engine.look_for_fans(), None, &ours, &settings).unwrap();
    engine.send(Command::SettingsSaved);
    all_play(&pc, &FANS);
    assert_eq!(engine.status().fans[0].uid, FAN_2, "it stays Fan 1");
    engine.quit();
}
