//! Driver for the AIO cooler LCD: handshake, device info, Live Mode JPEG
//! frames, backlight. The protocol is written up in `docs/protocol.md`.

pub mod fake;
pub mod null;
pub mod protocol;
mod transport;

use std::fmt;
use std::io;
use std::time::Duration;

use protocol::Command;
pub use transport::{find_port, SerialTransport, Transport, USB_PIDS, USB_VID};

/// Everything that can go wrong talking to the LCD.
#[derive(Debug)]
pub enum LcdError {
    /// No serial port with the LCD's USB IDs is connected.
    NotFound,
    /// Another process holds the port, usually the Vendor App.
    PortBusy(String),
    /// The LCD did not answer in time.
    NoReply,
    /// The LCD answered with something this driver cannot read.
    BadReply(String),
    Io(io::Error),
}

impl fmt::Display for LcdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(
                f,
                "no LCD found: no serial port with USB ID {USB_VID:04X}:{:04X} or {USB_VID:04X}:{:04X} is connected",
                USB_PIDS[0], USB_PIDS[1]
            ),
            Self::PortBusy(port) => write!(
                f,
                "{port} is in use by another program, most likely the Vendor App \
                 (LOVINGCOOL MONITOR). Quit it from its tray icon and try again"
            ),
            Self::NoReply => write!(f, "the LCD did not answer"),
            Self::BadReply(why) => write!(f, "unreadable reply from the LCD: {why}"),
            Self::Io(err) => write!(f, "serial I/O failed: {err}"),
        }
    }
}

impl std::error::Error for LcdError {}

impl From<io::Error> for LcdError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// What the LCD reports about itself in its handshake reply.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub model: String,
    pub uid: String,
    /// Firmware version, such as `4.0`.
    pub version: f32,
    /// Panel width and height in the panel's own orientation.
    pub width: u32,
    pub height: u32,
    /// How the panel is mounted, in degrees. At 90 or 270 the content is
    /// drawn with width and height swapped.
    pub angle: u32,
    /// The panel's region profile, such as `lm_v1`; empty when not reported.
    pub region: String,
}

/// Where a panel's picture sits inside its frame, in frame pixels: a black
/// margin along the panel's own top edge and rounded corners on the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub margin_top: u32,
    pub corner_radius: u32,
}

impl Screen {
    /// The Vendor App's region profiles, by the region the LCD reports. The
    /// 6.67" LCD (`lm_v1`, "SC70") is a phone panel whose camera hole sits
    /// at the middle of its top edge; the Vendor App draws every Theme below
    /// a 59 px margin there, with 55 px corners (its `region.style`,
    /// `marginTop: 59, borderRadius: 55`), so the hole falls on black
    /// (issue #18).
    fn for_region(region: &str) -> Option<Self> {
        match region {
            "lm_v1" => Some(Self {
                margin_top: 59,
                corner_radius: 55,
            }),
            _ => None,
        }
    }
}

impl DeviceInfo {
    fn parse(payload: &[u8]) -> Result<Self, LcdError> {
        let json: serde_json::Value = serde_json::from_slice(payload).map_err(|err| {
            LcdError::BadReply(match protocol::status_message(payload) {
                Some(status) => format!("LCD reported: {status}"),
                None => format!("device info is not JSON ({err})"),
            })
        })?;
        // The fields sit under "data"; accept them at the top level too.
        let data = json.get("data").unwrap_or(&json);
        let text = |key: &str| match data.get(key) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let number = |key: &str| text(key).parse::<f64>().ok();
        let dimension = |key: &str| {
            number(key)
                .filter(|n| *n >= 1.0)
                .map(|n| n as u32)
                .ok_or_else(|| LcdError::BadReply(format!("device info has no {key}")))
        };
        Ok(Self {
            model: text("model"),
            uid: text("uid"),
            version: number("version").unwrap_or(0.0) as f32,
            width: dimension("width")?,
            height: dimension("height")?,
            angle: number("angle").unwrap_or(0.0) as u32 % 360,
            region: match data.get("region") {
                Some(serde_json::Value::Object(o)) => o
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned(),
                _ => text("region"),
            },
        })
    }

    /// Size of the content as the user sees it, before any Live Mode scaling.
    /// A panel mounted at 90 or 270 degrees shows landscape content (the
    /// Vendor App's 2400×1080 Themes), whichever way round the LCD reports
    /// its own width and height.
    pub fn content_size(&self) -> (u32, u32) {
        let (long, short) = (self.width.max(self.height), self.width.min(self.height));
        match self.angle {
            90 | 270 => (long, short),
            _ => (self.width, self.height),
        }
    }

    /// Size Themes are drawn at for Live Mode, as the user sees it: the
    /// frame turned upright, less `screen`'s margin. The Vendor App streams
    /// 6.67" panels at half scale (`DEVICE_CONFIG.SIZE_667.rate`), so its
    /// 2400×1080 is 1200×540, and 1141×540 inside `lm_v1`'s margin. Pass
    /// [`DeviceInfo::screen`] to draw as the Vendor App does, `None` to use
    /// the whole panel.
    pub fn canvas_size(&self, screen: Option<Screen>) -> (u32, u32) {
        let (w, h) = self.frame_size();
        let h = h - screen.map_or(0, |s| s.margin_top.min(h - 1));
        match self.angle {
            90 | 270 => (h, w),
            _ => (w, h),
        }
    }

    /// Size of a Live Mode frame on the wire, in the panel's own
    /// orientation. The 6.67" panel is a portrait panel mounted at 90
    /// degrees, so it takes 540×1200 frames of landscape content turned a
    /// quarter clockwise (checked on the real LCD, issue #16).
    pub fn frame_size(&self) -> (u32, u32) {
        let (w, h) = self.content_size();
        let (w, h) = if self.is_667() {
            (w / 2, h / 2)
        } else {
            (w, h)
        };
        match self.angle {
            90 | 270 => (h, w),
            _ => (w, h),
        }
    }

    /// Where the Vendor App puts the picture in the frame, if the panel's
    /// region has a profile.
    pub fn screen(&self) -> Option<Screen> {
        Screen::for_region(&self.region)
    }

    /// Largest JPEG the LCD accepts in Live Mode, in bytes
    /// (`DEVICE_CONFIG.SIZE_667.maxSize`, else the firmware default).
    pub fn max_frame_bytes(&self) -> usize {
        let kib = if self.is_667() || self.width.max(self.height) >= 1024 {
            120
        } else if self.wraps_frames() {
            80
        } else {
            50
        };
        kib * 1024
    }

    /// Firmware newer than 2.8 wants each frame wrapped with length and sum.
    pub fn wraps_frames(&self) -> bool {
        self.version > 2.8
    }

    fn is_667(&self) -> bool {
        self.model.contains("6.67")
    }
}

/// Delays the Vendor App leaves between protocol steps.
const SETTLE_BEFORE_CLEAR: Duration = Duration::from_millis(500);
const SETTLE_AFTER_CLEAR: Duration = Duration::from_millis(200);
const SETTLE_BEFORE_SCREEN_OFF: Duration = Duration::from_millis(500);
/// Live Mode lapses when the LCD hears nothing for this long (the Vendor App
/// keeps it alive every 1.5 s); a frame after a longer gap enters it again.
pub const LIVE_LAPSES_AFTER: Duration = Duration::from_millis(1500);
/// The Vendor App gives up on a reply after 3 s.
const REPLY_IDLE_READS: u32 = 30;

/// A connected LCD.
pub struct Lcd<T: Transport> {
    transport: T,
    info: DeviceInfo,
    live: bool,
    /// When anything was last written, to tell whether Live Mode lapsed.
    last_write: Option<std::time::Instant>,
}

impl<T: Transport> Lcd<T> {
    /// Clears the LCD's input and reads its device info.
    pub fn connect(mut transport: T) -> Result<Self, LcdError> {
        transport.pause(SETTLE_BEFORE_CLEAR);
        transport.write_all(&protocol::END_OF_STREAM)?;
        transport.write_all(&protocol::CLEAR)?;
        transport.pause(SETTLE_AFTER_CLEAR);
        transport.write_all(&protocol::encode_command(Command::GetDeviceInfo, &[]))?;
        let info = read_reply(&mut transport, |reply| DeviceInfo::parse(&reply.payload))?;
        Ok(Self {
            transport,
            info,
            live: false,
            last_write: None,
        })
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Sets the backlight, 0 to 100.
    pub fn set_backlight(&mut self, level: u8) -> Result<(), LcdError> {
        let level = level.min(100);
        self.send(Command::SetBacklight, &[level])
    }

    /// Sets the display region (mask) the content is drawn for, such as the
    /// Vendor App's `lm_v1` for the 6.67" LCD.
    pub fn set_region(&mut self, region: &str) -> Result<(), LcdError> {
        self.send(Command::SetRegion, region.as_bytes())
    }

    /// Sends one JPEG in Live Mode, entering Live Mode first if needed.
    pub fn send_frame(&mut self, jpeg: &[u8]) -> Result<(), LcdError> {
        // A long gap (a Frame Cache built on a stalled thread, a slow disk)
        // may have let Live Mode lapse: enter it again before the frame.
        let lapsed = self
            .last_write
            .is_some_and(|at| at.elapsed() > LIVE_LAPSES_AFTER);
        if !self.live || lapsed {
            self.send(Command::Live, &[])?;
            self.live = true;
        }
        if self.info.wraps_frames() {
            self.transport.write_all(&protocol::encode_frame(jpeg))?;
        } else {
            self.transport.write_all(jpeg)?;
        }
        self.last_write = Some(std::time::Instant::now());
        Ok(())
    }

    /// Tells the LCD Live Mode is still on. Send at least every 1.5 s.
    pub fn keep_alive(&mut self) -> Result<(), LcdError> {
        self.send(Command::Live, &[])
    }

    /// Ends Live Mode and turns the LCD off, as the Vendor App does when
    /// Windows locks or sleeps.
    pub fn lcd_off(&mut self) -> Result<(), LcdError> {
        self.end_stream()?;
        self.transport.pause(SETTLE_BEFORE_SCREEN_OFF);
        self.send(Command::LcdOff, &[0, 0])
    }

    /// Ends Live Mode; the LCD goes back to its own content.
    pub fn end_stream(&mut self) -> Result<(), LcdError> {
        self.live = false;
        self.transport.write_all(&protocol::END_OF_STREAM)?;
        self.last_write = Some(std::time::Instant::now());
        Ok(())
    }

    /// Hands the transport back, for tests to inspect.
    pub fn into_transport(self) -> T {
        self.transport
    }

    fn send(&mut self, command: Command, payload: &[u8]) -> Result<(), LcdError> {
        self.transport
            .write_all(&protocol::encode_command(command, payload))?;
        self.last_write = Some(std::time::Instant::now());
        Ok(())
    }
}

/// Reads replies until `accept` takes one. Replies it rejects, such as
/// answers an earlier session left in the LCD's output, are skipped; if none
/// is accepted before the LCD goes quiet, the last rejection is returned.
fn read_reply<T: Transport, R>(
    transport: &mut T,
    accept: impl Fn(&protocol::Reply) -> Result<R, LcdError>,
) -> Result<R, LcdError> {
    let mut rejected = None;
    let mut received = Vec::new();
    let mut chunk = [0u8; 1024];
    let mut idle = 0;
    loop {
        match transport.read(&mut chunk) {
            Ok(0) => idle += 1,
            Ok(n) => {
                received.extend_from_slice(&chunk[..n]);
                while let Some((reply, end)) = protocol::scan_reply_at(&received) {
                    match accept(&reply) {
                        Ok(value) => return Ok(value),
                        Err(err) => rejected = Some(err),
                    }
                    received.drain(..end);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::TimedOut => idle += 1,
            Err(err) => return Err(err.into()),
        }
        if idle >= REPLY_IDLE_READS {
            return Err(rejected.unwrap_or(LcdError::NoReply));
        }
    }
}
