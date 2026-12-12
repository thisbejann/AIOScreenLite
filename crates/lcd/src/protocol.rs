//! Wire format of the LCD's serial protocol. See `docs/protocol.md`.

/// First two bytes of every command packet and every reply.
pub const MAGIC: [u8; 2] = [0x55, 0xAA];

/// Raw marker that ends a JPEG stream (two JPEG EOI markers).
pub const END_OF_STREAM: [u8; 4] = [0xFF, 0xD9, 0xFF, 0xD9];

/// Raw zero word the Vendor App writes after `END_OF_STREAM` to flush the
/// LCD's receive buffer before a handshake.
pub const CLEAR: [u8; 4] = [0x00, 0x00, 0x00, 0x00];

/// Command bytes this driver sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Command {
    /// Backlight level, payload `[level 0..=100]`. Vendor App name: `setLight`.
    SetBacklight = 0x03,
    /// Ask for the device-info JSON. Vendor App name: `getDeviceInfo`.
    GetDeviceInfo = 0x06,
    /// Enter (or keep alive) Live Mode. Vendor App sends it before the first
    /// frame and every 1.5 s while streaming.
    Live = 0x11,
    /// Screen off, payload `[0, 0]`. Vendor App name: `setMotionBeforeOffScreen`.
    ScreenOff = 0x14,
}

/// 16-bit sum of all bytes, as the LCD checks it.
pub fn checksum(bytes: &[u8]) -> u16 {
    bytes
        .iter()
        .fold(0u16, |sum, &b| sum.wrapping_add(u16::from(b)))
}

/// `55 AA <len u16 LE> <cmd> <payload> <sum u16 LE>`, where `len` counts the
/// whole packet and `sum` covers every byte before it.
pub fn encode_command(command: Command, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 7).expect("command payload over 64 KiB");
    let mut packet = Vec::with_capacity(payload.len() + 7);
    packet.extend_from_slice(&MAGIC);
    packet.extend_from_slice(&len.to_le_bytes());
    packet.push(command as u8);
    packet.extend_from_slice(payload);
    let sum = checksum(&packet);
    packet.extend_from_slice(&sum.to_le_bytes());
    packet
}

/// A Live Mode frame for firmware newer than 2.8:
/// `<jpeg len u32 LE> <jpeg> <sum u16 LE>`, the sum covering length and JPEG.
pub fn encode_frame(jpeg: &[u8]) -> Vec<u8> {
    let len = u32::try_from(jpeg.len()).expect("frame over 4 GiB");
    let mut packet = Vec::with_capacity(jpeg.len() + 6);
    packet.extend_from_slice(&len.to_le_bytes());
    packet.extend_from_slice(jpeg);
    let sum = checksum(&packet);
    packet.extend_from_slice(&sum.to_le_bytes());
    packet
}

/// One reply packet, framed like a command: `55 AA <len> <cmd> <payload> <sum>`.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub command: u8,
    pub payload: Vec<u8>,
}

/// Outcome of scanning received bytes for a reply.
#[derive(Debug, PartialEq, Eq)]
pub enum Scan {
    /// A full reply, and how many bytes of the buffer it consumed.
    Reply(Reply, usize),
    /// Not enough bytes yet.
    Incomplete,
}

/// Finds the first complete reply in `buf`, skipping any noise before `55 AA`.
pub fn scan_reply(buf: &[u8]) -> Scan {
    let Some(start) = buf.windows(2).position(|w| w == MAGIC) else {
        return Scan::Incomplete;
    };
    let packet = &buf[start..];
    if packet.len() < 5 {
        return Scan::Incomplete;
    }
    let len = usize::from(u16::from_le_bytes([packet[2], packet[3]]));
    if len < 7 {
        // A corrupt length can never complete; drop the magic and rescan.
        return match scan_reply(&buf[start + 2..]) {
            Scan::Reply(reply, used) => Scan::Reply(reply, start + 2 + used),
            Scan::Incomplete => Scan::Incomplete,
        };
    }
    if packet.len() < len {
        return Scan::Incomplete;
    }
    let reply = Reply {
        command: packet[4],
        payload: packet[5..len - 2].to_vec(),
    };
    Scan::Reply(reply, start + len)
}

/// Status codes the LCD answers with instead of JSON
/// (`DeviceConstant.receivedCode` in the Vendor App).
pub fn status_message(payload: &[u8]) -> Option<&'static str> {
    Some(match payload {
        [0x01] => "operation failed",
        [0x02] => "out of memory",
        [0x03] => "internal storage full",
        [0x04] => "SD card full",
        [0x05] => "file not found",
        [0x06] => "file open failed",
        [0x07] => "file write failed",
        _ => return None,
    })
}
