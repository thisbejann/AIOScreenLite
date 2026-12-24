//! Identify: a fan LCD shows its number for a few seconds, in place of its
//! Theme, so the user can tell which fan the settings window means.

use std::time::Duration;

use aioscreen_lcd::{DeviceInfo, Lcd, Transport};
use image::{Rgb, RgbImage};

use super::{Player, REFRESH};
use crate::render::text_image;
use crate::{to_panel, Clock, FontBook, FrameEncoder, PlaybackState, PlayerError};
use crate::{SensorSource, Settings};

/// How long the number stays.
pub const NUMBER_FOR: Duration = Duration::from_secs(5);

/// How much of the LCD's height a digit's line takes.
const LINE: f32 = 0.7;

/// `number` in white on black, the size of the canvas of the LCD that `info`
/// describes.
pub fn number_picture(number: usize, info: &DeviceInfo, fonts: &mut FontBook) -> RgbImage {
    let (w, h) = info.canvas_size();
    let mut picture = RgbImage::new(w, h);
    let digits = fonts
        .resolve(&["Segoe UI".to_owned()], true)
        .and_then(|font| text_image(&font, h as f32 * LINE, &number.to_string()));
    if let Some(digits) = digits {
        let left = w.saturating_sub(digits.width()) / 2;
        let top = h.saturating_sub(digits.height()) / 2;
        for (x, y, level) in digits.enumerate_pixels() {
            if left + x < w && top + y < h {
                picture.put_pixel(left + x, top + y, Rgb([level.0[0]; 3]));
            }
        }
    }
    picture
}

/// `picture` as the frame the LCD takes, turned and dimmed as its Themes are.
pub fn still_frame(
    picture: &RgbImage,
    info: &DeviceInfo,
    settings: &Settings,
) -> Result<Vec<u8>, PlayerError> {
    let turned = settings.rotation.turn(picture.clone());
    let frame = to_panel(turned, info, settings.screen(info), settings.brightness);
    FrameEncoder::new().encode(&frame, info.max_frame_bytes())
}

/// The number on the LCD now.
pub(super) struct Number {
    picture: RgbImage,
    until: Duration,
    lit: bool,
}

impl<T: Transport, S: SensorSource, C: Clock> Player<T, S, C> {
    /// Shows a [`number_picture`] on the LCD for `time`, whatever the Playback State;
    /// then what was there comes back.
    pub fn show_number(&mut self, picture: RgbImage, time: Duration) {
        self.number = Some(Number {
            picture,
            until: self.since_start() + time,
            lit: false,
        });
    }

    /// Sends the number, if one is up. Returns how long to wait before the
    /// next pass, or `None` when the Theme has the LCD.
    pub(super) fn step_number(&mut self, now: Duration) -> Result<Option<Duration>, PlayerError> {
        let Some(shown) = &mut self.number else {
            return Ok(None);
        };
        let left = shown.until.saturating_sub(now);
        let Some(lcd) = self.lcd.as_ref().filter(|_| !left.is_zero()) else {
            self.number = None;
            self.shown = None;
            if self.mode == PlaybackState::LcdOff {
                self.with_lcd(Lcd::lcd_off)?;
            }
            return Ok(None);
        };
        let first = !std::mem::replace(&mut shown.lit, true);
        let jpeg = still_frame(&shown.picture, lcd.info(), &self.settings)?;
        if first {
            // The LCD may be off.
            self.restore_backlight()?;
        }
        if self.with_lcd(|lcd| lcd.send_frame(&jpeg))?.is_some() {
            if let Some(tap) = &mut self.tap {
                let _ = tap.record(&jpeg, self.mode);
            }
        }
        Ok(Some(left.min(REFRESH)))
    }
}
