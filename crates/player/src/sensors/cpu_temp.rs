use super::{Reader, Readings};

/// The AMD SMN register that holds the current Tctl reading (family 17h and
/// later, which covers Ryzen 5000).
pub const THM_TCON_CUR_TMP: u32 = 0x0005_9800;

/// Reads a register of the AMD System Management Network. The real port is
/// PawnIO's `AMDFamily17` module.
pub trait SmnPort {
    fn read_smn(&mut self, address: u32) -> Option<u32>;
}

/// CPU temperature from the SMN thermal register.
pub struct CpuTemperature<P: SmnPort> {
    port: P,
}

impl<P: SmnPort> CpuTemperature<P> {
    pub fn new(port: P) -> Self {
        Self { port }
    }
}

impl<P: SmnPort> Reader for CpuTemperature<P> {
    fn sample(&mut self, out: &mut Readings) {
        let Some(raw) = self.port.read_smn(THM_TCON_CUR_TMP) else {
            return;
        };
        let celsius = tctl_celsius(raw);
        // A floating bus reads as all ones; keep only believable values.
        if (0.0..=150.0).contains(&celsius) {
            out.insert("cpuLayout_temperature", celsius);
        }
    }
}

/// Tctl in degrees from the raw register: 11 bits at 0.125 degrees, shifted
/// down by 49 when the range flag (bit 19) is set.
pub fn tctl_celsius(raw: u32) -> f64 {
    let degrees = f64::from(raw >> 21) * 0.125;
    if raw & 0x8_0000 != 0 {
        degrees - 49.0
    } else {
        degrees
    }
}
