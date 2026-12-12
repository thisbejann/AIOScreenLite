//! The player's settings: what each Trigger does, App Rules and the debounce.
//! They live in a human-editable TOML file and apply live when it is saved.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::PlaybackState;

/// What a Trigger does when it fires. Declared weakest first, so `Ord` is
/// "strongest wins": Keep running < Pause < Stop < LCD Off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TriggerAction {
    #[serde(alias = "keep-running")]
    Keep,
    Pause,
    Stop,
    LcdOff,
}

impl TriggerAction {
    pub fn playback_state(self) -> PlaybackState {
        match self {
            Self::Keep => PlaybackState::Playing,
            Self::Pause => PlaybackState::Paused,
            Self::Stop => PlaybackState::Stopped,
            Self::LcdOff => PlaybackState::LcdOff,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Keep => "keep running",
            Self::Pause => "pause",
            Self::Stop => "stop",
            Self::LcdOff => "LCD off",
        }
    }
}

/// The action of each general Trigger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Triggers {
    pub focused: TriggerAction,
    pub maximized: TriggerAction,
    pub fullscreen: TriggerAction,
    pub audio: TriggerAction,
    pub display_asleep: TriggerAction,
}

impl Default for Triggers {
    fn default() -> Self {
        Self {
            focused: TriggerAction::Keep,
            maximized: TriggerAction::Pause,
            fullscreen: TriggerAction::Stop,
            audio: TriggerAction::Keep,
            display_asleep: TriggerAction::LcdOff,
        }
    }
}

/// When an App Rule applies to its program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleWhen {
    Running,
    Focused,
}

/// A Trigger Action bound to one program (an executable name such as
/// `game.exe`, compared without regard to case).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppRule {
    pub program: String,
    pub when: RuleWhen,
    pub action: TriggerAction,
}

pub const DEFAULT_DEBOUNCE_MS: u64 = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// A change must hold this long before the player follows it.
    pub debounce_ms: u64,
    pub triggers: Triggers,
    #[serde(rename = "app_rule")]
    pub app_rules: Vec<AppRule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            triggers: Triggers::default(),
            app_rules: Vec::new(),
        }
    }
}

impl Settings {
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("settings serialize")
    }

    pub fn debounce(&self) -> Duration {
        Duration::from_millis(self.debounce_ms)
    }

    /// `%APPDATA%\AIOScreenLite\settings.toml`.
    pub fn default_path() -> Option<PathBuf> {
        let appdata = std::env::var_os("APPDATA")?;
        Some(
            PathBuf::from(appdata)
                .join("AIOScreenLite")
                .join("settings.toml"),
        )
    }
}

/// What a [`SettingsFile::poll`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Reload {
    Unchanged,
    /// The file was (re)read; the new settings are here.
    Loaded(Settings),
    /// The file is unreadable or invalid; the player keeps what it had.
    Invalid(String),
}

/// The settings file, checked for a newer save. A missing file means the
/// defaults.
pub struct SettingsFile {
    path: PathBuf,
    seen: Option<Option<(SystemTime, u64)>>,
}

impl SettingsFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            seen: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// One `stat`; the file is read only when its time or size changed.
    pub fn poll(&mut self) -> Reload {
        let stamp = fs::metadata(&self.path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if self.seen == Some(stamp) {
            return Reload::Unchanged;
        }
        if stamp.is_none() && matches!(self.seen, Some(Some(_))) {
            // A failed lookup of a file we had loaded: keep what we have.
            return Reload::Unchanged;
        }
        self.seen = Some(stamp);
        if stamp.is_none() {
            // Absent: the defaults.
            return Reload::Loaded(Settings::default());
        }
        match fs::read_to_string(&self.path) {
            Ok(text) => match Settings::parse(&text) {
                Ok(settings) => Reload::Loaded(settings),
                Err(why) => Reload::Invalid(why),
            },
            Err(why) => Reload::Invalid(why.to_string()),
        }
    }
}
