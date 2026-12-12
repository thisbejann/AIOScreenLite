use std::sync::Arc;
use std::time::Duration;

use aioscreen_lcd::{Lcd, Transport};

use crate::{
    encode_jpeg_from, Backdrop, Clock, DiagHub, FrameTap, PlaybackState, PlayerError, Renderer,
    SensorSource,
};

/// Widgets are checked this often, and the LCD is told Live Mode is still on
/// (it must hear something at least every 1.5 s).
pub const REFRESH: Duration = Duration::from_secs(1);

/// A little under [`REFRESH`], so a tick that lands early still samples.
const SAMPLE_EVERY: Duration = Duration::from_millis(900);

/// Until Triggers exist (#6) the player is always Playing.
const STATE: PlaybackState = PlaybackState::Playing;
const REASON: &str = "no Triggers yet";

/// Plays one Theme on the LCD.
///
/// Each [`tick`](Self::tick) reads the clock and the sensors, and sends a new
/// frame only when the Backdrop or some widget's text differs from the frame
/// the LCD already shows. Otherwise it only sends the Live Mode keep-alive.
pub struct Player<T: Transport, S: SensorSource, C: Clock> {
    lcd: Lcd<T>,
    renderer: Renderer,
    backdrop: Box<dyn Backdrop>,
    sensors: S,
    clock: C,
    start: Duration,
    shown: Option<(u64, Vec<String>)>,
    /// Widget texts and when they were read; sensors are sampled about once
    /// a second however fast the Background changes.
    texts: Option<(Duration, Vec<String>)>,
    quality: u8,
    tap: Option<FrameTap>,
    diag: Option<Arc<DiagHub>>,
}

impl<T: Transport, S: SensorSource, C: Clock> Player<T, S, C> {
    pub fn new(
        lcd: Lcd<T>,
        renderer: Renderer,
        backdrop: Box<dyn Backdrop>,
        sensors: S,
        clock: C,
    ) -> Self {
        let start = clock.monotonic();
        Self {
            lcd,
            renderer,
            backdrop,
            sensors,
            clock,
            start,
            shown: None,
            texts: None,
            quality: 95,
            tap: None,
            diag: None,
        }
    }

    /// Writes every frame sent from now on to `tap`.
    pub fn with_tap(mut self, tap: FrameTap) -> Self {
        self.tap = Some(tap);
        self
    }

    /// Reports to `diag` after every tick.
    pub fn with_diag(mut self, diag: Arc<DiagHub>) -> Self {
        self.diag = Some(diag);
        self
    }

    /// One pass: sends a frame if anything on it changed, else a keep-alive.
    /// Returns how long to wait before the next pass.
    pub fn tick(&mut self) -> Result<Duration, PlayerError> {
        let elapsed = self.clock.monotonic().saturating_sub(self.start);
        let due = self
            .texts
            .as_ref()
            .is_none_or(|(at, _)| elapsed.saturating_sub(*at) >= SAMPLE_EVERY);
        if due {
            self.sensors.refresh();
            let texts = self
                .renderer
                .texts(&self.clock.local_time(), &mut self.sensors);
            self.texts = Some((elapsed, texts));
        }
        let texts = self
            .texts
            .as_ref()
            .map(|(_, t)| t.clone())
            .unwrap_or_default();
        let (picture, id) = self.backdrop.frame(elapsed);
        let wanted = (id, texts);
        if self.shown.as_ref() == Some(&wanted) {
            self.lcd.keep_alive()?;
            if let Some(diag) = &self.diag {
                diag.kept_alive(STATE, REASON);
            }
        } else {
            let image = self.renderer.draw(picture, &wanted.1);
            let (jpeg, quality) = encode_jpeg_from(
                &image,
                self.lcd.info().max_frame_bytes(),
                self.quality.saturating_add(5),
            )?;
            self.quality = quality;
            self.lcd.send_frame(&jpeg)?;
            if let Some(tap) = &mut self.tap {
                // A full disk must not stop the LCD; the tap is an observer.
                let _ = tap.record(&jpeg, STATE);
            }
            if let Some(diag) = &self.diag {
                diag.frame_sent(STATE, REASON, &wanted.1);
            }
            self.shown = Some(wanted);
        }
        Ok(match self.backdrop.next_change(elapsed) {
            Some(change) => change.min(REFRESH),
            None => REFRESH,
        })
    }

    /// Ticks and waits until `keep_going` says stop. It is asked before every
    /// tick, with the clock.
    pub fn run(&mut self, mut keep_going: impl FnMut(&C) -> bool) -> Result<(), PlayerError> {
        while keep_going(&self.clock) {
            let began = self.clock.monotonic();
            let wait = self.tick()?;
            // Encoding and sending take time; do not add it to the interval.
            let spent = self.clock.monotonic().saturating_sub(began);
            self.clock.sleep(wait.saturating_sub(spent));
        }
        Ok(())
    }

    /// Turns the LCD off, as a clean quit does.
    pub fn lcd_off(&mut self) -> Result<(), PlayerError> {
        Ok(self.lcd.lcd_off()?)
    }

    /// Hands the LCD and clock back, for tests to inspect.
    pub fn into_parts(self) -> (Lcd<T>, C) {
        (self.lcd, self.clock)
    }
}
