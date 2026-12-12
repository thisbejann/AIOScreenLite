//! Protocol regression tests: what the driver writes to a fake LCD, compared
//! with golden transcripts in `tests/golden/`. Run with `UPDATE_GOLDEN=1` to
//! rewrite them after an intended wire-format change, then review the diff.

use std::path::PathBuf;

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_lcd::protocol::{encode_command, Command};
use aioscreen_lcd::{DeviceInfo, Lcd, LcdError, Screen};

/// The device-info reply of the user's 6.67" LCD. The field values come from
/// what the Vendor App stored for it in `config.json`; the framing is the
/// Vendor App's reply parser (`device.js` `listen`).
fn device_info_reply(version: &str) -> Vec<u8> {
    let json = format!(
        r#"{{"data":{{"uid":"876E00780422C204000B33020000B004","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"{version}","diplay_on":true,"region":"lm_v1"}}}}"#
    );
    encode_command(Command::GetDeviceInfo, json.as_bytes())
}

/// A tiny stand-in JPEG: start marker, four body bytes, end marker.
const JPEG: [u8; 8] = [0xFF, 0xD8, 0x01, 0x02, 0x03, 0x04, 0xFF, 0xD9];

fn connected(version: &str) -> Lcd<FakeTransport> {
    Lcd::connect(FakeTransport::replying([device_info_reply(version)])).expect("handshake")
}

fn assert_golden(name: &str, transcript: &str) {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "golden",
        &format!("{name}.txt"),
    ]
    .iter()
    .collect();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, transcript).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing {}; run with UPDATE_GOLDEN=1", path.display()))
        .replace("\r\n", "\n");
    assert_eq!(
        transcript,
        golden,
        "wire format changed against {}",
        path.display()
    );
}

#[test]
fn handshake() {
    let lcd = connected("4.0");
    assert_eq!(
        lcd.info(),
        &DeviceInfo {
            model: "D215-NOR-JD9365-6.67inch-hor".into(),
            uid: "876E00780422C204000B33020000B004".into(),
            version: 4.0,
            width: 1080,
            height: 2400,
            angle: 90,
            region: "lm_v1".into(),
        }
    );
    // Inside the Vendor App's margin over the camera hole, or the whole
    // panel (issue #18).
    let screen = lcd.info().screen();
    assert_eq!(
        screen,
        Some(Screen {
            margin_top: 59,
            corner_radius: 55
        })
    );
    assert_eq!(lcd.info().canvas_size(screen), (1141, 540));
    assert_eq!(lcd.info().canvas_size(None), (1200, 540));
    assert_eq!(lcd.info().frame_size(), (540, 1200));
    assert_eq!(lcd.info().max_frame_bytes(), 120 * 1024);
    assert_golden("handshake", &lcd.into_transport().transcript());
}

#[test]
fn frame() {
    let mut lcd = connected("4.0");
    lcd.send_frame(&JPEG).unwrap();
    lcd.keep_alive().unwrap();
    lcd.send_frame(&JPEG).unwrap();
    lcd.end_stream().unwrap();
    assert_golden("frame", &lcd.into_transport().transcript());
}

#[test]
fn frame_on_old_firmware_is_bare_jpeg() {
    let mut lcd = connected("2.8");
    lcd.send_frame(&JPEG).unwrap();
    assert_golden("frame_firmware_2_8", &lcd.into_transport().transcript());
}

#[test]
fn full_size_frame_carries_its_length() {
    let jpeg: Vec<u8> = (0..120 * 1024).map(|i| i as u8).collect();
    let mut lcd = connected("4.0");
    lcd.send_frame(&jpeg).unwrap();
    assert_golden("frame_120k", &lcd.into_transport().transcript());
}

#[test]
fn brightness() {
    let mut lcd = connected("4.0");
    lcd.set_backlight(0).unwrap();
    lcd.set_backlight(42).unwrap();
    lcd.set_backlight(100).unwrap();
    lcd.set_backlight(250).unwrap(); // clamped to 100
    assert_golden("brightness", &lcd.into_transport().transcript());
}

#[test]
fn backlight_off_and_on() {
    let mut lcd = connected("4.0");
    lcd.send_frame(&JPEG).unwrap();
    lcd.lcd_off().unwrap();
    lcd.set_backlight(100).unwrap();
    assert_golden("backlight", &lcd.into_transport().transcript());
}

#[test]
fn reply_split_across_reads_after_noise() {
    let reply = device_info_reply("4.0");
    let (head, tail) = reply.split_at(9);
    let mut first = vec![0x00, 0xFF, 0x55];
    first.extend_from_slice(head);
    let lcd = Lcd::connect(FakeTransport::replying([first, tail.to_vec()])).unwrap();
    assert_eq!(lcd.info().canvas_size(None), (1200, 540));
}

#[test]
fn silent_lcd_is_no_reply() {
    let err = Lcd::connect(FakeTransport::default()).err().unwrap();
    assert!(matches!(err, LcdError::NoReply), "{err}");
}

#[test]
fn status_code_reply_is_reported() {
    let reply = encode_command(Command::GetDeviceInfo, &[0x02]);
    let err = Lcd::connect(FakeTransport::replying([reply]))
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "unreadable reply from the LCD: LCD reported: out of memory"
    );
}

#[test]
fn a_frame_after_a_long_silence_enters_live_mode_again() {
    use aioscreen_lcd::fake::Event;
    let mut lcd = connected("4.0");
    lcd.send_frame(&JPEG).unwrap();
    lcd.send_frame(&JPEG).unwrap();
    // Nothing written for longer than Live Mode lasts (a stalled player).
    std::thread::sleep(aioscreen_lcd::LIVE_LAPSES_AFTER + std::time::Duration::from_millis(200));
    lcd.send_frame(&JPEG).unwrap();
    let live = encode_command(Command::Live, &[]);
    let lives = lcd
        .into_transport()
        .events
        .iter()
        .filter(|e| matches!(e, Event::Write(bytes) if *bytes == live))
        .count();
    assert_eq!(lives, 2, "entered once, and again after the silence");
}

/// Issue #16: the real 6.67" LCD reports its panel as 2400×1080 at angle 90,
/// the opposite way round from the Vendor App's stored copy. Either way the
/// content is landscape, drawn at 1200×540, and goes out turned into
/// portrait 540×1200 frames (checked on the real LCD).
#[test]
fn panel_at_90_degrees_draws_landscape_and_sends_portrait_whichever_way_it_reports() {
    for (w, h) in [(2400, 1080), (1080, 2400)] {
        let json = format!(
            r#"{{"data":{{"uid":"X","width":{w},"height":{h},"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0"}}}}"#
        );
        let reply = encode_command(Command::GetDeviceInfo, json.as_bytes());
        let lcd = Lcd::connect(FakeTransport::replying([reply])).expect("handshake");
        assert_eq!(lcd.info().content_size(), (2400, 1080), "reported {w}x{h}");
        assert_eq!(
            lcd.info().canvas_size(None),
            (1200, 540),
            "reported {w}x{h}"
        );
        assert_eq!(lcd.info().frame_size(), (540, 1200), "reported {w}x{h}");
    }
}

/// Issue #16: a reply an earlier session left behind (here a bare status
/// packet) must not be taken for the device info.
#[test]
fn connect_skips_a_stale_reply_before_the_device_info() {
    let stale = encode_command(Command::Live, &[0x00]);
    let mut bytes = stale;
    bytes.extend_from_slice(&device_info_reply("4.0"));
    let lcd = Lcd::connect(FakeTransport::replying([bytes])).expect("handshake");
    assert_eq!(lcd.info().model, "D215-NOR-JD9365-6.67inch-hor");
}
