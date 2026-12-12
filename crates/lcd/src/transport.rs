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

/// USB IDs of the LCD's serial interface (Vendor App `vidWhiteList`,
/// `pidWhiteList`).
pub const USB_VID: u16 = 0x33C3;
pub const USB_PIDS: [u16; 2] = [0x7791, 0x7788];

const BAUD_RATE: u32 = 2_000_000;
pub(crate) const READ_TIMEOUT: Duration = Duration::from_millis(100);

/// The LCD's USB serial port.
pub struct SerialTransport {
    port: Box<dyn SerialPort>,
}

impl SerialTransport {
    /// Opens `name` (such as `COM4`), or the first port with the LCD's USB IDs.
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
        Ok(Self { port })
    }
}

/// Port name of the first connected LCD.
pub fn find_port() -> Result<String, LcdError> {
    let ports = serialport::available_ports().map_err(|err| LcdError::Io(err.into()))?;
    ports
        .into_iter()
        .find(|port| {
            matches!(&port.port_type, SerialPortType::UsbPort(usb)
                if usb.vid == USB_VID && USB_PIDS.contains(&usb.pid))
        })
        .map(|port| port.port_name)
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
        self.port.write_all(bytes)?;
        self.port.flush()
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.port.read(buf)
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
