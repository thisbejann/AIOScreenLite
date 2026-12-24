use std::io::{self, Read, Write};
use std::time::Duration;

use serialport::{SerialPort, SerialPortType};

use crate::LcdError;

/// The byte pipe to the LCD. The player core and tests inject their own; the
/// real one is [`SerialTransport`].
pub trait Transport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Reads whatever arrived. `Ok(0)` or `ErrorKind::TimedOut` means nothing
    /// came within the transport's read timeout.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    /// Waits between protocol steps. A fake records it instead of sleeping.
    fn pause(&mut self, duration: Duration);
}

/// USB IDs of the AIO LCD's serial interface (Vendor App `vidWhiteList`,
/// `pidWhiteList`).
pub const USB_VID: u16 = 0x33C3;
pub const USB_PIDS: [u16; 2] = [0x7791, 0x7788];
/// USB product ID of a Jungle Leopard fan LCD, which has the same vendor ID.
pub const FAN_USB_PID: u16 = 0x7792;

/// Which product an LCD belongs to, as its USB ID tells before it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LcdKind {
    Aio,
    Fan,
}

impl LcdKind {
    /// The LCD with this USB ID, or `None` for any other device.
    pub fn of_usb(vid: u16, pid: u16) -> Option<Self> {
        match pid {
            _ if vid != USB_VID => None,
            FAN_USB_PID => Some(Self::Fan),
            _ => USB_PIDS.contains(&pid).then_some(Self::Aio),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Aio => "AIO",
            Self::Fan => "fan",
        }
    }
}

/// A serial port an LCD is connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LcdPort {
    /// Such as `COM4`.
    pub name: String,
    pub kind: LcdKind,
}

const BAUD_RATE: u32 = 2_000_000;
pub(crate) const READ_TIMEOUT: Duration = Duration::from_millis(100);

/// The LCD's USB serial port.
pub struct SerialTransport {
    port: Answered<Box<dyn SerialPort>>,
}

/// A port that closes only once the LCD has gone quiet. A fan LCD answers every
/// command, within 22 ms where measured. If the port closes before that, it
/// hangs, and is back only after its USB reset, 10 to 20 s later.
struct Answered<P: Read>(P);

impl<P: Read> Drop for Answered<P> {
    fn drop(&mut self) {
        let mut chunk = [0u8; 1024];
        // A read that times out ([`READ_TIMEOUT`]) means the LCD has gone
        // quiet. The limit is for one that never does.
        for _ in 0..20 {
            if !matches!(self.0.read(&mut chunk), Ok(1..)) {
                break;
            }
        }
    }
}

impl SerialTransport {
    /// Opens `name` (such as `COM4`), or the AIO LCD's port.
    pub fn open(name: Option<&str>) -> Result<Self, LcdError> {
        let name = match name {
            Some(name) => name.to_owned(),
            None => find_port()?,
        };
        let mut port = serialport::new(&name, BAUD_RATE)
            .timeout(READ_TIMEOUT)
            .open()
            .map_err(|err| open_error(&name, err))?;
        port.write_data_terminal_ready(true)
            .map_err(|err| LcdError::Io(err.into()))?;
        Ok(Self {
            port: Answered(port),
        })
    }
}

/// Port name of the first connected AIO LCD.
pub fn find_port() -> Result<String, LcdError> {
    default_port(&lcd_ports()?).map(str::to_owned)
}

/// Every connected LCD, found by USB ID without opening it.
pub fn lcd_ports() -> Result<Vec<LcdPort>, LcdError> {
    let ports = serialport::available_ports().map_err(|err| LcdError::Io(err.into()))?;
    Ok(ports
        .into_iter()
        .filter_map(|port| {
            let SerialPortType::UsbPort(usb) = &port.port_type else {
                return None;
            };
            let kind = LcdKind::of_usb(usb.vid, usb.pid)?;
            Some(LcdPort {
                name: port.port_name,
                kind,
            })
        })
        .collect())
}

/// The port used when none is named: the first AIO LCD. A fan LCD is only
/// ever used by name.
pub fn default_port(ports: &[LcdPort]) -> Result<&str, LcdError> {
    ports
        .iter()
        .find(|port| port.kind == LcdKind::Aio)
        .map(|port| port.name.as_str())
        .ok_or(LcdError::NotFound)
}

/// Windows grants a COM port to one process. A second open fails with
/// ERROR_ACCESS_DENIED, which `serialport` reports as `NoDevice`, the same
/// kind as a missing port. A port that is still listed is therefore held.
fn open_error(name: &str, err: serialport::Error) -> LcdError {
    let listed = || {
        serialport::available_ports()
            .is_ok_and(|ports| ports.iter().any(|p| p.port_name.eq_ignore_ascii_case(name)))
    };
    match err.kind() {
        serialport::ErrorKind::NoDevice if listed() => LcdError::PortBusy(name.to_owned()),
        serialport::ErrorKind::NoDevice => LcdError::NotFound,
        _ => LcdError::Io(err.into()),
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.port.0.write_all(bytes)?;
        self.port.0.flush()
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.port.0.read(buf)
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use super::*;

    /// A fan LCD's side of the port: what it has yet to say, and whether the
    /// port closed on it before it was done.
    struct Fan {
        to_say: VecDeque<Vec<u8>>,
        hung: Rc<Cell<bool>>,
    }

    impl Read for Fan {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let said = self.to_say.pop_front();
            let said = said.ok_or(io::ErrorKind::TimedOut)?;
            buf[..said.len()].copy_from_slice(&said);
            Ok(said.len())
        }
    }

    impl Drop for Fan {
        fn drop(&mut self) {
            self.hung.set(!self.to_say.is_empty());
        }
    }

    #[test]
    fn a_port_closes_only_after_the_fan_has_answered() {
        // What a real fan answered to a brightness and to LCD Off.
        let light = vec![0x55, 0xAA, 0x08, 0x00, 0x03, 0x00, 0x0A, 0x01];
        let off = vec![0x55, 0xAA, 0x08, 0x00, 0x14, 0x00, 0x1B, 0x01];
        for to_say in [vec![], vec![light.clone()], vec![light, off]] {
            let hung = Rc::new(Cell::new(false));
            drop(Answered(Fan {
                to_say: to_say.into(),
                hung: Rc::clone(&hung),
            }));
            assert!(!hung.get());
        }
    }
}
