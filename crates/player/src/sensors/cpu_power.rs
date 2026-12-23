use std::time::Duration;

use super::{Reader, Readings};

/// RAPL power unit: bits 12:8 hold `n`, and one energy count is `1 / 2^n` J.
pub const MSR_PWR_UNIT: u32 = 0xC001_0299;
/// RAPL package energy: a 32-bit count since boot that wraps.
pub const MSR_PKG_ENERGY_STAT: u32 = 0xC001_029B;

/// Samples come about once a second. Over a long gap (LCD Off, the PC asleep)
/// the counter may have wrapped or been reset, so the difference says nothing.
const LONGEST_INTERVAL: Duration = Duration::from_secs(10);
const HIGHEST_WATTS: f64 = 1000.0;

/// Reads a model-specific register of the CPU. The real port is PawnIO's
/// `AMDFamily17` module.
pub trait MsrPort {
    fn read_msr(&mut self, register: u32) -> Option<u64>;
}

/// CPU package power: the energy used since the previous sample over the time
/// it took.
pub struct CpuPower<P: MsrPort, N: FnMut() -> Duration> {
    port: P,
    /// Monotonic time.
    now: N,
    /// The energy count of the previous sample, and when it was read.
    last: Option<(u32, Duration)>,
}

impl<P: MsrPort, N: FnMut() -> Duration> CpuPower<P, N> {
    pub fn new(port: P, now: N) -> Self {
        let mut power = Self {
            port,
            now,
            last: None,
        };
        power.last = power.energy();
        power
    }

    fn energy(&mut self) -> Option<(u32, Duration)> {
        let count = self.port.read_msr(MSR_PKG_ENERGY_STAT)?;
        Some((count as u32, (self.now)()))
    }
}

impl<P: MsrPort, N: FnMut() -> Duration> Reader for CpuPower<P, N> {
    fn sample(&mut self, out: &mut Readings) {
        let Some((count, at)) = self.energy() else {
            return;
        };
        let Some((before, then)) = self.last.replace((count, at)) else {
            return;
        };
        let elapsed = at.saturating_sub(then);
        if elapsed.is_zero() || elapsed > LONGEST_INTERVAL {
            return;
        }
        let Some(unit) = self.port.read_msr(MSR_PWR_UNIT) else {
            return;
        };
        let joules = f64::from(count.wrapping_sub(before)) / f64::from(1u32 << (unit >> 8 & 0x1F));
        let watts = joules / elapsed.as_secs_f64();
        // A counter that stands still or was reset is not a reading.
        if watts > 0.0 && watts <= HIGHEST_WATTS {
            out.insert("cpuLayout_powerDraw", watts);
        }
    }
}
