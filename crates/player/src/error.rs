use std::fmt;

use aioscreen_lcd::LcdError;
use aioscreen_theme::ThemeError;

#[derive(Debug)]
pub enum PlayerError {
    Lcd(LcdError),
    Theme(ThemeError),
    /// The Background cannot be loaded or encoded.
    Media(String),
    /// The Theme needs something a later ticket builds.
    Unsupported(String),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lcd(err) => err.fmt(f),
            Self::Theme(err) => err.fmt(f),
            Self::Media(why) | Self::Unsupported(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for PlayerError {}

impl From<LcdError> for PlayerError {
    fn from(err: LcdError) -> Self {
        Self::Lcd(err)
    }
}

impl From<ThemeError> for PlayerError {
    fn from(err: ThemeError) -> Self {
        Self::Theme(err)
    }
}
