//! Stand-ins for the player's inputs, for tests and dry runs.

use std::collections::HashMap;
use std::time::Duration;

use crate::{Clock, LocalTime, SensorSource};

/// A clock that only moves when the player sleeps.
pub struct FakeClock {
    elapsed: Duration,
    start: LocalTime,
}

impl FakeClock {
    pub fn starting_at(start: LocalTime) -> Self {
        Self {
            elapsed: Duration::ZERO,
            start,
        }
    }
}

impl Clock for FakeClock {
    fn monotonic(&self) -> Duration {
        self.elapsed
    }

    fn local_time(&self) -> LocalTime {
        self.start.plus_seconds(self.elapsed.as_secs())
    }

    fn sleep(&mut self, duration: Duration) {
        self.elapsed += duration;
    }
}

/// Sensors that return fixed readings.
#[derive(Default)]
pub struct FakeSensors(pub HashMap<String, f64>);

impl FakeSensors {
    pub fn with(source: &str, value: f64) -> Self {
        Self(HashMap::from([(source.to_owned(), value)]))
    }
}

impl SensorSource for FakeSensors {
    fn read(&mut self, source: &str) -> Option<f64> {
        self.0.get(source).copied()
    }
}

/// Signals a test scripts: it holds a [`PcState`] and the test changes it,
/// through the handle, while the player runs.
#[derive(Clone, Default)]
pub struct FakeSignals {
    state: std::sync::Arc<std::sync::Mutex<crate::PcState>>,
    needs: std::sync::Arc<std::sync::Mutex<crate::Needs>>,
}

impl FakeSignals {
    pub fn set(&self, change: impl FnOnce(&mut crate::PcState)) {
        change(&mut self.state.lock().unwrap());
    }

    /// What the player last asked to have watched.
    pub fn needs(&self) -> crate::Needs {
        self.needs.lock().unwrap().clone()
    }
}

impl crate::Signals for FakeSignals {
    fn state(&mut self) -> crate::PcState {
        self.state.lock().unwrap().clone()
    }

    fn configure(&mut self, needs: &crate::Needs) {
        self.needs.lock().unwrap().clone_from(needs);
    }
}
