//! The Jungle Leopard fan LCD (issue #57): told apart from the AIO LCD by its
//! USB ID, never the default, and driven with 360×360 frames.

use aioscreen_lcd::fake::FakeTransport;
use aioscreen_lcd::protocol::{encode_command, Command};
use aioscreen_lcd::{default_port, Lcd, LcdError, LcdKind, LcdPort};

fn port(name: &str, kind: LcdKind) -> LcdPort {
    LcdPort {
        name: name.to_owned(),
        kind,
    }
}

#[test]
fn an_lcd_is_known_by_its_usb_id() {
    assert_eq!(LcdKind::of_usb(0x33C3, 0x7791), Some(LcdKind::Aio));
    assert_eq!(LcdKind::of_usb(0x33C3, 0x7788), Some(LcdKind::Aio));
    assert_eq!(LcdKind::of_usb(0x33C3, 0x7792), Some(LcdKind::Fan));
    assert_eq!(LcdKind::of_usb(0x33C3, 0x1234), None);
    assert_eq!(LcdKind::of_usb(0x1A86, 0x7792), None, "another vendor");
}

#[test]
fn the_default_lcd_is_the_aio_even_when_fans_come_first() {
    let ports = [
        port("COM3", LcdKind::Fan),
        port("COM5", LcdKind::Fan),
        port("COM9", LcdKind::Aio),
    ];
    assert_eq!(default_port(&ports).unwrap(), "COM9");
}

#[test]
fn a_fan_alone_is_never_the_default_lcd() {
    let err = default_port(&[port("COM3", LcdKind::Fan)]).unwrap_err();
    assert!(matches!(err, LcdError::NotFound), "{err}");
}

#[test]
fn a_fan_takes_square_frames_of_at_most_80_kb() {
    let json = r#"{"data":{"uid":"FA0000000001","width":360,"height":360,"angle":180,"model":"TXW818-ST7716-1.5inch-hor","version":"3.2","region":{"label":"product.v4","value":"fanCoolDevice_v4"}}}"#;
    let reply = encode_command(Command::GetDeviceInfo, json.as_bytes());
    let mut lcd = Lcd::connect(FakeTransport::replying([reply])).expect("handshake");
    let info = lcd.info();
    assert_eq!(info.region, "fanCoolDevice_v4");
    assert_eq!(info.content_size(), (360, 360));
    assert_eq!(info.canvas_size(), (360, 360));
    assert_eq!(info.frame_size(), (360, 360));
    assert_eq!(info.max_frame_bytes(), 80 * 1024);
    assert_eq!(info.screen(), None, "no camera hole to hide");
    // Firmware 3.2 wants the length and sum around each frame:
    // 4 + FF + D8 + FF + D9 = 0x03B3.
    lcd.send_frame(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
    let transcript = lcd.into_transport().transcript();
    assert!(
        transcript.ends_with("write 04 00 00 00 FF D8 FF D9 B3 03\n"),
        "{transcript}"
    );
}
