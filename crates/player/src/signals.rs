//! Where the player learns what the PC is doing.
//!
//! [`Signals`] is the seam: the real source ([`WatchedSignals`], Windows
//! only) is driven by WinEvent hooks, the power broadcast and, only while a
//! setting needs it, a light poll of the audio meter and the process list.
//! Tests script a source and assert what the player did.

use std::time::Duration;

use crate::PcState;

/// What the current settings need watched, so a signal nobody reads costs
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// The audio Trigger can change the Playback State.
    pub audio: bool,
    /// Programs (lower case) whose "running" an App Rule asks about.
    pub programs: Vec<String>,
}

pub trait Signals {
    /// The PC as it is now.
    fn state(&mut self) -> PcState;

    /// Tells the source what the settings need; called at start and
    /// whenever the settings change.
    fn configure(&mut self, _needs: &Needs) {}

    /// Sleeps up to `max`, returning early when the PC changed. Returns
    /// `false` when it cannot sleep, and the caller sleeps on its clock.
    fn wait(&mut self, _max: Duration) -> bool {
        false
    }
}

/// A PC that never does anything: the player stays Playing.
pub struct NoSignals;

impl Signals for NoSignals {
    fn state(&mut self) -> PcState {
        PcState::default()
    }
}

/// Decides "audio is playing" from one loudness reading per poll (five a
/// second): on once three of the last five polls were loud (about a second
/// of real signal, so a click is ignored and speech or music with gaps counts),
/// off after ten quiet polls (about two seconds).
#[derive(Default)]
pub struct AudioGate {
    history: u32,
    on: bool,
}

impl AudioGate {
    pub fn push(&mut self, loud: bool) -> bool {
        self.history = (self.history << 1 | u32::from(loud)) & 0x3FF;
        self.on = if self.on {
            self.history != 0
        } else {
            (self.history & 0x1F).count_ones() >= 3
        };
        self.on
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
