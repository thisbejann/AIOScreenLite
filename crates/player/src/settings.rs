//! The player's settings: what each Trigger does, App Rules and the debounce.
//! They live in a human-editable TOML file and apply live when it is saved.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use aioscreen_lcd::LcdKind;
use serde::{Deserialize, Serialize};

use crate::{PlaybackState, Rotation};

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

/// One LCD's own settings, by the `uid` it reports. A fan LCD plays only when
/// it has them; the AIO LCD's may leave out what the file's top level says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LcdSettings {
    pub uid: String,
    /// The Theme it plays (its id); `None` means the first that fits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Degrees clockwise, any whole number.
    #[serde(default)]
    pub rotation: i32,
    /// 0 to 100; `None` means [`DEFAULT_BRIGHTNESS`] on a fan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
}

pub const DEFAULT_DEBOUNCE_MS: u64 = 500;
pub const DEFAULT_BRIGHTNESS: u8 = 100;
pub const DEFAULT_CACHE_LIMIT_MB: u64 = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// The Theme the AIO LCD plays (its id); `None` means the first that fits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// A change must hold this long before the player follows it.
    pub debounce_ms: u64,
    /// Video Backgrounds play at this rate, 1 to 60. Applies when the Theme
    /// next loads (the tray app reloads it at once).
    pub fps: u32,
    /// The AIO LCD's backlight level, 0 to 100. Applies live.
    pub brightness: u8,
    /// Draw Themes inside the Vendor App's black margin, which hides the
    /// 6.67" LCD's camera hole; off uses the whole panel. Applies live.
    pub hide_camera_hole: bool,
    /// Frame Caches together stay under this, oldest-used evicted first.
    pub cache_limit_mb: u64,
    pub triggers: Triggers,
    #[serde(rename = "app_rule")]
    pub app_rules: Vec<AppRule>,
    #[serde(rename = "lcd", skip_serializing_if = "Vec::is_empty")]
    pub lcds: Vec<LcdSettings>,
    /// How this LCD's picture is turned: not a key of the file, but set by
    /// [`Settings::for_lcd`].
    #[serde(skip)]
    pub rotation: Rotation,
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
            lcds: Vec::new(),
            rotation: Rotation::NONE,
        }
    }
}

impl Settings {
    /// Where Themes go on the LCD `info` describes: inside its
    /// [`Screen`](aioscreen_lcd::Screen) margin, or the whole panel.
    pub fn screen(&self, info: &aioscreen_lcd::DeviceInfo) -> Option<aioscreen_lcd::Screen> {
        self.hide_camera_hole.then(|| info.screen()).flatten()
    }

    /// The settings as the LCD `uid` has them: its own Theme, rotation and
    /// brightness, and the rest, which every LCD shares. `None` for a fan LCD
    /// without a `[[lcd]]` table, which is not played.
    pub fn for_lcd(&self, kind: LcdKind, uid: &str) -> Option<Self> {
        let own = self.lcds.iter().find(|lcd| lcd.uid == uid);
        let (theme, brightness) = match kind {
            LcdKind::Aio => (self.theme.clone(), self.brightness),
            LcdKind::Fan => {
                own?;
                (None, DEFAULT_BRIGHTNESS)
            }
        };
        Some(Self {
            theme: own.and_then(|lcd| lcd.theme.clone()).or(theme),
            brightness: own.and_then(|lcd| lcd.brightness).unwrap_or(brightness),
            rotation: Rotation::from_degrees(own.map_or(0, |lcd| lcd.rotation)),
            lcds: Vec::new(),
            ..self.clone()
        })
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
        let levels = settings.lcds.iter().filter_map(|lcd| lcd.brightness);
        if let Some(level) = levels.chain([settings.brightness]).find(|l| *l > 100) {
            return Err(format!("brightness is 0 to 100, not {level}"));
        }
        for (i, lcd) in settings.lcds.iter().enumerate() {
            if lcd.uid.is_empty() {
                return Err("an [[lcd]] table has an empty uid".to_owned());
            }
            if settings.lcds[..i].iter().any(|other| other.uid == lcd.uid) {
                return Err(format!("two [[lcd]] tables have the uid {}", lcd.uid));
            }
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
    /// The one LCD whose settings are wanted, if not the whole file.
    lcd: Option<(LcdKind, String)>,
    seen: Option<Option<(SystemTime, u64)>>,
}

impl SettingsFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lcd: None,
            seen: None,
        }
    }

    /// Gives the settings as the LCD `uid` has them ([`Settings::for_lcd`]).
    /// A fan LCD whose table is gone keeps the ones it had.
    pub fn for_lcd(mut self, kind: LcdKind, uid: &str) -> Self {
        self.lcd = Some((kind, uid.to_owned()));
        self
    }

    fn loaded(&self, settings: Settings) -> Reload {
        match &self.lcd {
            Some((kind, uid)) => settings
                .for_lcd(*kind, uid)
                .map_or(Reload::Unchanged, Reload::Loaded),
            None => Reload::Loaded(settings),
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
            return self.loaded(Settings::default());
        }
        match fs::read_to_string(&self.path) {
            Ok(text) => match Settings::parse(&text) {
                Ok(settings) => self.loaded(settings),
                Err(why) => Reload::Invalid(why),
            },
            Err(why) => Reload::Invalid(why.to_string()),
        }
    }
}
