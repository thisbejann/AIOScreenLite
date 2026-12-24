//! Where Sensor Widgets get their readings.
//!
//! [`SensorSource`] is the seam the player reads through. [`LiveSensors`] is
//! the real one: it samples a list of [`Reader`]s once per refresh (about once
//! a second) and answers every widget from that one sample, so a Theme with
//! six widgets costs the same as one with a single widget.
//!
//! The readers are built from small ports so tests can swap the hardware out:
//! CPU temperature and power through PawnIO ([`SmnPort`], [`MsrPort`]), GPU
//! through AMD ADLX, CPU load and memory through Windows (see ADR 0002).

mod cpu_power;
mod cpu_temp;
#[cfg(windows)]
pub(crate) mod dll;
mod gpu;
mod hub;
#[cfg(windows)]
mod pawnio;
mod system;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub use cpu_power::{CpuPower, MsrPort, MSR_PKG_ENERGY_STAT, MSR_PWR_UNIT};
pub use cpu_temp::{tctl_celsius, CpuTemperature, SmnPort, THM_TCON_CUR_TMP};
pub use gpu::{GpuMetrics, GpuSample, GpuSensors};
pub use hub::SensorHub;
pub use system::{CpuLoad, CpuTimes, Memory, MemoryStatus, SystemPort};

/// Where Sensor Widgets get their readings.
pub trait SensorSource {
    /// Takes a fresh sample. The player calls it once per tick, before it
    /// reads any widget.
    fn refresh(&mut self) {}

    /// The current reading for a Vendor App data source such as
    /// `cpuLayout_temperature`, or `None` when it is not available.
    fn read(&mut self, source: &str) -> Option<f64>;
}

/// No sensors at all: every widget shows "--".
pub struct NoSensors;

impl SensorSource for NoSensors {
    fn read(&mut self, _source: &str) -> Option<f64> {
        None
    }
}

/// One sample: Vendor App data source name to value.
pub type Readings = HashMap<&'static str, f64>;

/// Fills in the readings it can give. A reading it cannot give is left out,
/// which the widget shows as "--".
pub trait Reader {
    fn sample(&mut self, out: &mut Readings);
}

/// The newest sample of a [`LiveSensors`], shared with whoever else draws
/// readings: the Theme Editor's canvas shows what the LCD shows without a
/// second set of readers.
#[derive(Clone, Default)]
pub struct SharedReadings(Arc<Mutex<Readings>>);

impl SharedReadings {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the shared sample.
    pub fn publish(&self, values: &Readings) {
        self.0.lock().unwrap().clone_from(values);
    }

    /// Sets one reading (for tests).
    pub fn set(&self, source: &'static str, value: f64) {
        self.0.lock().unwrap().insert(source, value);
    }
}

impl SensorSource for SharedReadings {
    fn read(&mut self, source: &str) -> Option<f64> {
        self.0.lock().unwrap().get(source).copied()
    }
}

/// Real sensor readings, sampled once per [`refresh`](SensorSource::refresh).
pub struct LiveSensors {
    readers: Vec<Box<dyn Reader>>,
    values: Readings,
    shared: Option<SharedReadings>,
}

impl LiveSensors {
    pub fn from_readers(readers: Vec<Box<dyn Reader>>) -> Self {
        Self {
            readers,
            values: Readings::new(),
            shared: None,
        }
    }

    /// Publishes every sample to `shared` as well.
    pub fn publishing_to(mut self, shared: SharedReadings) -> Self {
        self.shared = Some(shared);
        self
    }

    /// The readers this PC supports. A sensor that cannot start (no PawnIO,
    /// not elevated, no AMD GPU) logs one line saying why and shows "--".
    pub fn start() -> Self {
        let mut readers: Vec<Box<dyn Reader>> = Vec::new();
        #[cfg(windows)]
        {
            readers.push(Box::new(CpuLoad::new(system::WindowsSystem)));
            readers.push(Box::new(Memory::new(system::WindowsSystem)));
            match gpu::open_adlx() {
                Ok(adlx) => readers.push(Box::new(GpuSensors::new(adlx))),
                Err(why) => eprintln!("aioscreen: GPU sensors show \"--\": {why}"),
            }
            match pawnio::open_amd17() {
                Ok(port) => {
                    let port = std::rc::Rc::new(port);
                    let started = std::time::Instant::now();
                    readers.push(Box::new(CpuTemperature::new(port.clone())));
                    readers.push(Box::new(CpuPower::new(port, move || started.elapsed())));
                }
                Err(why) => eprintln!("aioscreen: CPU temperature and power show \"--\": {why}"),
            }
        }
        // CPU load and power are differences between two samples; let the first
        // one cover a real interval so the first frame already shows it.
        std::thread::sleep(std::time::Duration::from_millis(150));
        Self::from_readers(readers)
    }
}

impl SensorSource for LiveSensors {
    fn refresh(&mut self) {
        self.values.clear();
        for reader in &mut self.readers {
            reader.sample(&mut self.values);
        }
        if let Some(shared) = &self.shared {
            shared.publish(&self.values);
        }
    }

    fn read(&mut self, source: &str) -> Option<f64> {
        self.values.get(source).copied()
    }
}
