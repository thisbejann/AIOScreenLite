//! The playback policy: a pure function from (settings, PC state) to the
//! Playback State the player should be in, and the debounce that decides
//! when the player follows it.

use std::time::Duration;

use crate::settings::{RuleWhen, Settings, TriggerAction};
use crate::PlaybackState;

/// What the PC is doing, normalized by a [`Signals`](crate::Signals) source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PcState {
    /// The foreground program (lower-case executable name) when it is
    /// another app: not the player, not the desktop or taskbar.
    pub focused: Option<String>,
    /// Another app has a maximized window, on any monitor.
    pub maximized: bool,
    /// Another app has a window covering a whole monitor.
    pub fullscreen: bool,
    /// Another app has played a real audio signal for about a second.
    pub audio: bool,
    pub display_asleep: bool,
    /// Which of the programs App Rules watch are running (lower-case).
    pub running: Vec<String>,
    /// Which programs hold the maximized and fullscreen windows. The policy
    /// reads only the two flags; Diag shows these so a check can tell whose
    /// window it is.
    pub maximized_by: Vec<String>,
    pub fullscreen_by: Vec<String>,
}

impl PcState {
    /// One line for Diag.
    pub fn summary(&self) -> String {
        format!(
            "focused={} maximized={} [{}] fullscreen={} [{}] audio={} display_asleep={} running=[{}]",
            self.focused.as_deref().unwrap_or("-"),
            self.maximized,
            self.maximized_by.join(","),
            self.fullscreen,
            self.fullscreen_by.join(","),
            self.audio,
            self.display_asleep,
            self.running.join(",")
        )
    }
}

/// The answer: what to do, and why, in words Diag can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub action: TriggerAction,
    pub reason: String,
}

impl Decision {
    pub fn state(&self) -> PlaybackState {
        self.action.playback_state()
    }
}

/// A program name as App Rules compare it: the file name, lower case.
pub fn program_key(program: &str) -> String {
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    name.trim().to_lowercase()
}

/// App Rules that match take precedence over the general Triggers, the
/// strongest of them winning. Otherwise the strongest firing Trigger wins.
pub fn decide(settings: &Settings, pc: &PcState) -> Decision {
    let matching = settings.app_rules.iter().filter(|rule| {
        let key = program_key(&rule.program);
        match rule.when {
            RuleWhen::Running => pc.running.contains(&key),
            RuleWhen::Focused => pc.focused.as_deref() == Some(key.as_str()),
        }
    });
    if let Some(rule) = matching.max_by_key(|rule| rule.action) {
        let when = match rule.when {
            RuleWhen::Running => "running",
            RuleWhen::Focused => "focused",
        };
        return Decision {
            action: rule.action,
            reason: format!(
                "App Rule: {} {when} -> {}",
                program_key(&rule.program),
                rule.action.name()
            ),
        };
    }
    let t = &settings.triggers;
    let fired = [
        (pc.display_asleep, "display asleep", t.display_asleep),
        (pc.fullscreen, "fullscreen app", t.fullscreen),
        (pc.maximized, "maximized app", t.maximized),
        (pc.audio, "audio playing", t.audio),
        (pc.focused.is_some(), "other app focused", t.focused),
    ];
    let Some(strongest) = fired
        .iter()
        .filter(|(on, _, _)| *on)
        .map(|(_, _, action)| *action)
        .max()
    else {
        return Decision {
            action: TriggerAction::Keep,
            reason: "no Trigger fired".to_owned(),
        };
    };
    let names: Vec<&str> = fired
        .iter()
        .filter(|(on, _, action)| *on && *action == strongest)
        .map(|(_, name, _)| *name)
        .collect();
    Decision {
        action: strongest,
        reason: format!("{} -> {}", names.join(" + "), strongest.name()),
    }
}

/// The policy during an Edit Preview: Triggers and App Rules are ignored,
/// except the display sleeping, which still does what the settings say.
pub fn decide_preview(settings: &Settings, pc: &PcState) -> Decision {
    if pc.display_asleep {
        let action = settings.triggers.display_asleep;
        return Decision {
            action,
            reason: format!("display asleep -> {} (Edit Preview)", action.name()),
        };
    }
    Decision {
        action: TriggerAction::Keep,
        reason: "Edit Preview".to_owned(),
    }
}

/// Holds the Playback State until a different one has been wanted without
/// a break for the debounce time, so an alt-tab flicker changes nothing.
pub struct Debounce {
    applied: Option<PlaybackState>,
    candidate: Option<(PlaybackState, Duration)>,
}

impl Debounce {
    pub fn new() -> Self {
        Self {
            applied: None,
            candidate: None,
        }
    }

    pub fn applied(&self) -> Option<PlaybackState> {
        self.applied
    }

    /// Feeds what is wanted `now`; returns the state to be in. The first
    /// wish is followed at once.
    pub fn step(&mut self, wanted: PlaybackState, now: Duration, wait: Duration) -> PlaybackState {
        let Some(applied) = self.applied else {
            self.applied = Some(wanted);
            return wanted;
        };
        if wanted == applied {
            self.candidate = None;
            return applied;
        }
        match self.candidate {
            Some((state, since)) if state == wanted => {
                if now.saturating_sub(since) >= wait {
                    self.applied = Some(wanted);
                    self.candidate = None;
                    return wanted;
                }
            }
            _ => self.candidate = Some((wanted, now)),
        }
        applied
    }

    /// Follows `wanted` at once, as for a change the user asked for.
    pub fn force(&mut self, wanted: PlaybackState) -> PlaybackState {
        self.applied = Some(wanted);
        self.candidate = None;
        wanted
    }

    /// How long until a pending change would be followed.
    pub fn pending(&self, now: Duration, wait: Duration) -> Option<Duration> {
        self.candidate
            .map(|(_, since)| wait.saturating_sub(now.saturating_sub(since)))
    }
}

impl Default for Debounce {
    fn default() -> Self {
        Self::new()
    }
}
