use std::fmt;
use std::time::Duration;

/// A rate this close to the one asked for counts as reached.
const REACHED: f64 = 0.95;

/// Drawing and sending for this much of the time leaves no room for more.
const BUSY: f64 = 0.9;

/// How fast a [`Player`](crate::Player) played while it was Playing on a
/// connected LCD.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayReport {
    pub played: Duration,
    /// New pictures sent.
    pub frames: u64,
    /// The Background's frames per second; `None` when it stands still.
    pub rate: Option<u32>,
    /// How many of the Background's frames the player was on time for,
    /// counting those that repeat the picture before and are not sent.
    pub on_time: u64,
    /// Time spent reading the Background, drawing and encoding.
    pub drawing: Duration,
    /// Time spent writing pictures to the LCD.
    pub sending: Duration,
    /// Pictures written, counting one sent again to keep the LCD lit.
    pub writes: u64,
}

/// What kept the frame rate from being higher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The Background stands still, so only a widget brings a new frame.
    StillBackground,
    /// The rate asked for was reached.
    Rate,
    /// The video repeats pictures: it has fewer frames than the rate.
    Video,
    /// Writing a frame to the LCD takes too long.
    Sending,
    /// Drawing and encoding a frame takes too long.
    Drawing,
    /// There was time to spare, but the PC woke the player late.
    Waking,
}

impl PlayReport {
    pub fn fps(&self) -> f64 {
        if self.played.is_zero() {
            0.0
        } else {
            self.frames as f64 / self.played.as_secs_f64()
        }
    }

    pub fn limit(&self) -> Limit {
        let Some(rate) = self.rate else {
            return Limit::StillBackground;
        };
        let played = self.played.as_secs_f64();
        let enough = f64::from(rate) * played * REACHED;
        if self.frames as f64 >= enough {
            Limit::Rate
        } else if self.on_time as f64 >= enough {
            Limit::Video
        } else if (self.drawing + self.sending).as_secs_f64() < played * BUSY {
            Limit::Waking
        } else if self.sending >= self.drawing {
            Limit::Sending
        } else {
            Limit::Drawing
        }
    }
}

impl fmt::Display for PlayReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (fps, seconds) = (self.fps(), self.played.as_secs_f64());
        write!(f, "{fps:.1} fps: {} frames in {seconds:.1} s", self.frames)?;
        if self.frames == 0 {
            return Ok(());
        }
        let each = |time: Duration, count: u64| time.as_secs_f64() * 1000.0 / count as f64;
        let drawing = each(self.drawing, self.frames);
        let sending = each(self.sending, self.writes);
        write!(
            f,
            " ({drawing:.1} ms drawing, {sending:.1} ms sending each)\nlimited by "
        )?;
        let rate = self.rate.unwrap_or_default();
        match self.limit() {
            Limit::StillBackground => write!(
                f,
                "the Theme: its Background stands still, so a frame is sent when a widget changes"
            ),
            Limit::Rate => write!(f, "the {rate} fps asked for"),
            Limit::Video => write!(
                f,
                "the video: it has fewer frames than the {rate} fps asked for"
            ),
            Limit::Sending => write!(f, "the LCD: sending takes too long for {rate} fps"),
            Limit::Drawing => write!(f, "the PC: drawing takes too long for {rate} fps"),
            Limit::Waking => write!(f, "the PC: it woke the player too late for {rate} fps"),
        }
    }
}
