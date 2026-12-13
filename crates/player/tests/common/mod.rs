#![allow(dead_code)]

use std::path::PathBuf;

use aioscreen_lcd::fake::{Event, FakeTransport};
use aioscreen_lcd::protocol::{encode_command, Command, MAGIC};
use aioscreen_lcd::Lcd;
use aioscreen_player::{FontBook, Renderer, Sample};
use aioscreen_theme::{find, Library, Theme};

pub fn manifest(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

pub fn library() -> Library {
    Library::new(manifest("tests/fixtures/library"))
}

pub fn theme(label: &str) -> Theme {
    let themes = library().themes().unwrap();
    find(&themes, label).unwrap().clone()
}

/// Only the fixture font, so renders are the same on every machine.
pub fn fonts() -> FontBook {
    FontBook::new(vec![manifest("tests/fixtures/fonts")])
}

pub fn renderer(theme: &Theme) -> Renderer {
    Renderer::new(theme, 1200, &mut fonts())
}

/// Samples as the diag pipe reports them.
pub fn texts_of(samples: Vec<Sample>) -> Vec<String> {
    samples.iter().map(Sample::to_string).collect()
}

/// The device-info reply of the user's 6.67" LCD (firmware 4.0).
pub fn connected_lcd() -> Lcd<FakeTransport> {
    let json = r#"{"data":{"uid":"876E00780422C204000B33020000B004","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0","region":"lm_v1"}}"#;
    let reply = encode_command(Command::GetDeviceInfo, json.as_bytes());
    Lcd::connect(FakeTransport::replying([reply])).expect("handshake")
}

/// What reached the fake LCD after the handshake.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    /// A Live Mode command (`0x11`): entering Live Mode, or a keep-alive.
    Live,
    /// Anything else in command framing, by command byte.
    Command(u8),
    /// A JPEG frame (firmware 4.0 wraps it with a length and a sum).
    Frame(Vec<u8>),
    /// The raw end-of-stream marker.
    EndOfStream,
}

pub fn sent(transport: &FakeTransport) -> Vec<Sent> {
    transport
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Write(bytes) => Some(bytes),
            Event::Pause(_) => None,
        })
        // The handshake: end-of-stream, clear word, get-device-info.
        .skip(3)
        .map(|bytes| {
            if bytes.starts_with(&MAGIC) {
                match bytes[4] {
                    0x11 => Sent::Live,
                    other => Sent::Command(other),
                }
            } else if bytes.as_slice() == [0xFF, 0xD9, 0xFF, 0xD9] {
                Sent::EndOfStream
            } else {
                // <len u32 LE> <jpeg> <sum u16 LE>
                Sent::Frame(bytes[4..bytes.len() - 2].to_vec())
            }
        })
        .collect()
}

pub fn frames(sent: &[Sent]) -> usize {
    sent.iter().filter(|s| matches!(s, Sent::Frame(_))).count()
}

/// How many times the picture changed: a frame sent again unchanged, as
/// each tick does to keep the LCD lit, does not count.
pub fn distinct_frames(sent: &[Sent]) -> usize {
    let mut last: Option<&Vec<u8>> = None;
    let mut count = 0;
    for s in sent {
        if let Sent::Frame(jpeg) = s {
            if last != Some(jpeg) {
                count += 1;
            }
            last = Some(jpeg);
        }
    }
    count
}
