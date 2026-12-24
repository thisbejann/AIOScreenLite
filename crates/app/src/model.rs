//! What the settings window edits: the settings file, saved whole on every
//! change. The player reads the file (it applies a save live), so the window
//! and a hand edit reach the player the same way.

use std::path::{Path, PathBuf};

use aioscreen_lcd::LcdKind;
use aioscreen_player::{AppRule, LcdSettings, RuleWhen, Settings, TriggerAction, MAX_FPS};

/// The general Triggers in the order the window lists them, with the label
/// it shows.
pub const TRIGGERS: [(Trigger, &str, &str); 5] = [
    (
        Trigger::Focused,
        "Another app is focused",
        "Any window other than the desktop has the keyboard focus.",
    ),
    (
        Trigger::Maximized,
        "Another app is maximized",
        "A maximized window, on any monitor.",
    ),
    (
        Trigger::Fullscreen,
        "Another app is fullscreen",
        "A window covers a whole monitor without a title bar, as games do.",
    ),
    (
        Trigger::Audio,
        "Another app is playing audio",
        "Sound has played for about a second. Silent sessions are ignored.",
    ),
    (
        Trigger::DisplayAsleep,
        "The display is asleep",
        "Windows turned the monitors off.",
    ),
];

/// Every Trigger Action, weakest first, as the window names them.
pub const ACTIONS: [(TriggerAction, &str); 4] = [
    (TriggerAction::Keep, "Keep running"),
    (TriggerAction::Pause, "Pause"),
    (TriggerAction::Stop, "Stop"),
    (TriggerAction::LcdOff, "LCD Off"),
];

pub const WHENS: [(RuleWhen, &str); 2] = [
    (RuleWhen::Running, "While running"),
    (RuleWhen::Focused, "While focused"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Focused,
    Maximized,
    Fullscreen,
    Audio,
    DisplayAsleep,
}

pub fn action_index(action: TriggerAction) -> usize {
    ACTIONS.iter().position(|(a, _)| *a == action).unwrap_or(0)
}

pub fn action_at(index: usize) -> TriggerAction {
    ACTIONS.get(index).map_or(TriggerAction::Keep, |(a, _)| *a)
}

pub fn when_index(when: RuleWhen) -> usize {
    WHENS.iter().position(|(w, _)| *w == when).unwrap_or(0)
}

pub fn when_at(index: usize) -> RuleWhen {
    WHENS.get(index).map_or(RuleWhen::Running, |(w, _)| *w)
}

/// The settings in `path`; a missing file is the defaults.
fn read(path: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Settings::parse(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(err) => Err(err.to_string()),
    }
}

/// The AIO LCD's own table. What it leaves out is said at the top level, so
/// an edit goes where the value in force comes from.
fn own_table(settings: &mut Settings, uid: Option<String>) -> Option<&mut LcdSettings> {
    let uid = uid?;
    settings.lcds.iter_mut().find(|lcd| lcd.uid == uid)
}

pub struct SettingsModel {
    path: PathBuf,
    settings: Settings,
    /// The AIO LCD's uid, once it is known: a `[[lcd]]` table of its own
    /// comes before the file's top level.
    aio: Option<String>,
    /// Why the file could not be read, when it could not. The window shows
    /// it, and nothing is saved over the file until it reads again: it may
    /// hold App Rules and Triggers the user typed by hand.
    problem: Option<String>,
}

impl SettingsModel {
    /// Reads `path`. A missing file is the defaults; an invalid one is the
    /// defaults plus a problem to show.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let (settings, problem) = match read(&path) {
            Ok(settings) => (settings, None),
            Err(why) => (Settings::default(), Some(why)),
        };
        Self {
            path,
            settings,
            aio: None,
            problem,
        }
    }

    /// The model of the AIO LCD with this uid.
    pub fn for_aio(mut self, uid: Option<String>) -> Self {
        self.aio = uid;
        self
    }

    /// The settings as the AIO LCD has them.
    pub fn aio(&self) -> Settings {
        let uid = self.aio.as_deref().unwrap_or_default();
        self.settings
            .for_lcd(LcdKind::Aio, uid)
            .expect("the AIO LCD always has settings")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Applies `change` to the file as it is now (a hand edit made while the
    /// window was open is kept) and saves it. A file that does not read is
    /// never overwritten: the edit is refused with the reason.
    fn edit(&mut self, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        match read(&self.path) {
            Ok(settings) => {
                self.settings = settings;
                self.problem = None;
            }
            Err(why) => {
                self.problem = Some(why.clone());
                return Err(format!(
                    "{} has a mistake, so nothing was saved: {why}. Fix it by hand, or delete it \
                     to start from the defaults.",
                    self.path.display()
                ));
            }
        }
        let mut next = self.settings.clone();
        change(&mut next);
        if next == self.settings {
            return Ok(());
        }
        next.save(&self.path)
            .map_err(|e| format!("cannot save {}: {e}", self.path.display()))?;
        self.settings = next;
        self.problem = None;
        Ok(())
    }

    pub fn set_trigger(&mut self, trigger: Trigger, action: TriggerAction) -> Result<(), String> {
        self.edit(|s| {
            let t = &mut s.triggers;
            *match trigger {
                Trigger::Focused => &mut t.focused,
                Trigger::Maximized => &mut t.maximized,
                Trigger::Fullscreen => &mut t.fullscreen,
                Trigger::Audio => &mut t.audio,
                Trigger::DisplayAsleep => &mut t.display_asleep,
            } = action;
        })
    }

    pub fn trigger(&self, trigger: Trigger) -> TriggerAction {
        let t = &self.settings.triggers;
        match trigger {
            Trigger::Focused => t.focused,
            Trigger::Maximized => t.maximized,
            Trigger::Fullscreen => t.fullscreen,
            Trigger::Audio => t.audio,
            Trigger::DisplayAsleep => t.display_asleep,
        }
    }

    /// Adds a rule for `program` (a path is reduced to its file name). A rule
    /// for the same program and "when" is replaced, not doubled.
    pub fn add_rule(
        &mut self,
        program: &str,
        when: RuleWhen,
        action: TriggerAction,
    ) -> Result<(), String> {
        let name = program
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(program)
            .trim()
            .to_owned();
        if name.is_empty() {
            return Err("pick a program first".into());
        }
        self.edit(|s| {
            let rule = AppRule {
                program: name.clone(),
                when,
                action,
            };
            match s
                .app_rules
                .iter_mut()
                .find(|r| r.when == when && r.program.eq_ignore_ascii_case(&name))
            {
                Some(existing) => *existing = rule,
                None => s.app_rules.push(rule),
            }
        })
    }

    pub fn set_rule(
        &mut self,
        index: usize,
        when: RuleWhen,
        action: TriggerAction,
    ) -> Result<(), String> {
        self.edit(|s| {
            if let Some(rule) = s.app_rules.get_mut(index) {
                rule.when = when;
                rule.action = action;
            }
        })
    }

    pub fn remove_rule(&mut self, index: usize) -> Result<(), String> {
        self.edit(|s| {
            if index < s.app_rules.len() {
                s.app_rules.remove(index);
            }
        })
    }

    pub fn set_theme(&mut self, id: &str) -> Result<(), String> {
        let aio = self.aio.clone();
        self.edit(|s| match own_table(s, aio).map(|lcd| &mut lcd.theme) {
            Some(theme @ Some(_)) => *theme = Some(id.to_owned()),
            _ => s.theme = Some(id.to_owned()),
        })
    }

    pub fn set_brightness(&mut self, level: u8) -> Result<(), String> {
        let (aio, level) = (self.aio.clone(), level.min(100));
        self.edit(|s| match own_table(s, aio).map(|lcd| &mut lcd.brightness) {
            Some(brightness @ Some(_)) => *brightness = Some(level),
            _ => s.brightness = level,
        })
    }

    pub fn set_hide_camera_hole(&mut self, hide: bool) -> Result<(), String> {
        self.edit(|s| s.hide_camera_hole = hide)
    }

    pub fn set_fps(&mut self, fps: u32) -> Result<(), String> {
        self.edit(|s| s.fps = fps.clamp(1, MAX_FPS))
    }

    pub fn set_debounce_ms(&mut self, ms: u64) -> Result<(), String> {
        self.edit(|s| s.debounce_ms = ms.min(10_000))
    }

    pub fn set_cache_limit_mb(&mut self, mb: u64) -> Result<(), String> {
        self.edit(|s| s.cache_limit_mb = mb.max(256))
    }
}
