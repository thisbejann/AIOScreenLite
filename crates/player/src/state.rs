/// What the LCD is doing, in the Glossary's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
    LcdOff,
}

impl PlaybackState {
    /// Lower-case name, used in Frame Tap file names and Diag.
    pub fn name(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::LcdOff => "lcd-off",
        }
    }
}
