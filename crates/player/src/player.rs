use std::time::Duration;

use aioscreen_lcd::{Lcd, Transport};

use crate::{encode_jpeg, Backdrop, Clock, PlayerError, Renderer, SensorSource};

/// Widgets are checked this often, and the LCD is told Live Mode is still on
/// (it must hear something at least every 1.5 s).
pub const REFRESH: Duration = Duration::from_secs(1);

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
        }
    }

    /// One pass: sends a frame if anything on it changed, else a keep-alive.
    /// Returns how long to wait before the next pass.
    pub fn tick(&mut self) -> Result<Duration, PlayerError> {
        let elapsed = self.clock.monotonic().saturating_sub(self.start);
        let texts = self
            .renderer
            .texts(&self.clock.local_time(), &mut self.sensors);
        let (picture, id) = self.backdrop.frame(elapsed);
        let wanted = (id, texts);
        if self.shown.as_ref() == Some(&wanted) {
            self.lcd.keep_alive()?;
        } else {
            let image = self.renderer.draw(picture, &wanted.1);
            let jpeg = encode_jpeg(&image, self.lcd.info().max_frame_bytes())?;
            self.lcd.send_frame(&jpeg)?;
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
