//! A made-up LCD for `--dry-run`: it answers the handshake like the user's
//! 6.67" panel, or like a fan LCD, and throws away everything written to it.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::protocol::{encode_command, Command};
use crate::{Lcd, LcdError, LcdKind, Transport};

const AIO_INFO: &str = r#"{"data":{"uid":"DRYRUN","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0","region":"lm_v1"}}"#;
const FAN_INFO: &str = r#"{"data":{"uid":"DRYRUN-FAN","width":360,"height":360,"angle":180,"model":"TXW818-ST7716-1.5inch-hor","version":"3.2","region":"fanCoolDevice_v4"}}"#;

pub struct NullTransport {
    reply: Option<Vec<u8>>,
    sent: Arc<AtomicUsize>,
}

impl Transport for NullTransport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sent.fetch_add(bytes.len(), Ordering::Relaxed);
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(reply) = self.reply.take() else {
            return Err(io::ErrorKind::TimedOut.into());
        };
        buf[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }

    /// Dry runs skip the settling delays.
    fn pause(&mut self, _duration: Duration) {}
}

/// An AIO LCD that goes nowhere, and the count of bytes written to it.
pub fn connect() -> Result<(Lcd<NullTransport>, Arc<AtomicUsize>), LcdError> {
    connect_kind(LcdKind::Aio)
}

/// [`connect`], for either kind of LCD.
pub fn connect_kind(kind: LcdKind) -> Result<(Lcd<NullTransport>, Arc<AtomicUsize>), LcdError> {
    let info = match kind {
        LcdKind::Aio => AIO_INFO,
        LcdKind::Fan => FAN_INFO,
    };
    let sent = Arc::new(AtomicUsize::new(0));
    let transport = NullTransport {
        reply: Some(encode_command(Command::GetDeviceInfo, info.as_bytes())),
        sent: Arc::clone(&sent),
    };
    Ok((Lcd::connect(transport)?, sent))
}
