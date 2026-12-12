//! A made-up LCD for `--dry-run`: it answers the handshake like the user's
//! 6.67" panel and throws away everything written to it.

use std::cell::Cell;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use crate::protocol::{encode_command, Command};
use crate::{Lcd, LcdError, Transport};

const DEVICE_INFO: &str = r#"{"data":{"uid":"DRYRUN","width":1080,"height":2400,"angle":90,"model":"D215-NOR-JD9365-6.67inch-hor","version":"4.0","region":"lm_v1"}}"#;

pub struct NullTransport {
    reply: Option<Vec<u8>>,
    sent: Rc<Cell<usize>>,
}

impl Transport for NullTransport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sent.set(self.sent.get() + bytes.len());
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

/// An LCD that goes nowhere, and the count of bytes written to it.
pub fn connect() -> Result<(Lcd<NullTransport>, Rc<Cell<usize>>), LcdError> {
    let sent = Rc::new(Cell::new(0));
    let transport = NullTransport {
        reply: Some(encode_command(
            Command::GetDeviceInfo,
            DEVICE_INFO.as_bytes(),
        )),
        sent: Rc::clone(&sent),
    };
    Ok((Lcd::connect(transport)?, sent))
}
