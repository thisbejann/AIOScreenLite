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
pub const DEFAULT_BRIGHTNESS: u8 = 100;
pub const DEFAULT_CACHE_LIMIT_MB: u64 = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The Theme the tray app plays (its id); `None` means the first that fits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// A change must hold this long before the player follows it.
    pub debounce_ms: u64,
    /// Video Backgrounds play at this rate, 1 to 60. Applies when the Theme
    /// next loads (the tray app reloads it at once).
    pub fps: u32,
    /// LCD backlight level, 0 to 100. Applies live.
    pub brightness: u8,
    /// Draw Themes inside the Vendor App's black margin, which hides the
    /// 6.67" LCD's camera hole; off uses the whole panel. Applies when the
    /// Theme next loads (the tray app reloads it at once).
    pub hide_camera_hole: bool,
    /// Frame Caches together stay under this, oldest-used evicted first.
    pub cache_limit_mb: u64,
    pub triggers: Triggers,
    #[serde(rename = "app_rule")]
    pub app_rules: Vec<AppRule>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: None,
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            fps: crate::DEFAULT_FPS,
            brightness: DEFAULT_BRIGHTNESS,
            hide_camera_hole: true,
            cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
            triggers: Triggers::default(),
            app_rules: Vec::new(),
        }
    }
}

impl Settings {
    /// Where Themes go on the LCD `info` describes: inside its
    /// [`Screen`](aioscreen_lcd::Screen) margin, or the whole panel.
    pub fn screen(&self, info: &aioscreen_lcd::DeviceInfo) -> Option<aioscreen_lcd::Screen> {
        self.hide_camera_hole.then(|| info.screen()).flatten()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let settings: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if !(1..=crate::MAX_FPS).contains(&settings.fps) {
            return Err(format!(
                "fps is 1 to {}, not {}",
                crate::MAX_FPS,
                settings.fps
            ));
        }
        if settings.brightness > 100 {
            return Err(format!(
                "brightness is 0 to 100, not {}",
                settings.brightness
            ));
        }
        Ok(settings)
    }

    /// Writes the file whole, through a temporary file renamed over it, so
    /// the player never reads half a save.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("toml.saving");
        fs::write(&temp, self.to_toml())?;
        fs::rename(&temp, path)
    }

    pub fn cache_limit_bytes(&self) -> u64 {
        self.cache_limit_mb.saturating_mul(1024 * 1024)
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
