use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::{LiveSensors, SensorSource, SharedReadings};

/// A sample this recent answers the next player too. A little under the
/// player's own interval, so one player alone always gets a new sample.
const FRESH: Duration = Duration::from_millis(800);

/// Drivers that hang cost a frame, not the player.
const PATIENCE: Duration = Duration::from_millis(500);

/// One set of sensors for every player, on a thread of its own. A sample is
/// taken only when a player asks and the last one is old, so four LCDs cost
/// what one does and none is read while they are all off.
#[derive(Clone)]
pub struct SensorHub {
    ask: Sender<()>,
    /// When the last sample was taken.
    taken: Arc<(Mutex<Option<Instant>>, Condvar)>,
    readings: SharedReadings,
}

fn fresh(taken: &Option<Instant>) -> bool {
    taken.is_some_and(|at| at.elapsed() < FRESH)
}

impl SensorHub {
    /// `open` runs on the hub's thread: the readers never leave it.
    pub fn start(open: impl FnOnce() -> LiveSensors + Send + 'static) -> Self {
        let (ask, asked) = mpsc::channel();
        let taken = Arc::new((Mutex::new(None), Condvar::new()));
        let readings = SharedReadings::new();
        let (out, done) = (readings.clone(), Arc::clone(&taken));
        // Ends when the last handle, which holds the sender, is dropped.
        std::thread::Builder::new()
            .name("sensors".into())
            .spawn(move || {
                let mut sensors = open().publishing_to(out);
                while asked.recv().is_ok() {
                    if fresh(&done.0.lock().unwrap()) {
                        continue;
                    }
                    let at = Instant::now();
                    sensors.refresh();
                    *done.0.lock().unwrap() = Some(at);
                    done.1.notify_all();
                }
            })
            .expect("spawn the sensor thread");
        Self {
            ask,
            taken,
            readings,
        }
    }

    /// The newest sample, for whoever else draws readings.
    pub fn readings(&self) -> SharedReadings {
        self.readings.clone()
    }
}

impl SensorSource for SensorHub {
    fn refresh(&mut self) {
        let taken = self.taken.0.lock().unwrap();
        if !fresh(&taken) {
            let _ = self.ask.send(());
            let stale = |taken: &mut Option<Instant>| !fresh(taken);
            let _ = self.taken.1.wait_timeout_while(taken, PATIENCE, stale);
        }
    }

    fn read(&mut self, source: &str) -> Option<f64> {
        self.readings.read(source)
    }
}
