use std::sync::Arc;
use std::time::Duration;

use aioscreen_lcd::{Lcd, LcdError, Transport};
use image::RgbImage;

pub mod number;
pub mod preview;

use crate::policy::{decide, decide_preview, program_key, Debounce, Decision};
use crate::settings::{Reload, RuleWhen, Settings, SettingsFile, TriggerAction};
use crate::{
    Backdrop, Clock, DiagHub, FrameEncoder, FrameTap, Needs, NoSignals, PlayReport, PlaybackState,
    PlayerError, Renderer, Sample, SensorSource, Signals,
};
use number::Number;
use preview::{HostState, Preview, PreviewFile};

/// Widgets are checked this often, and the LCD is told Live Mode is still on
/// (it must hear something at least every 1.5 s).
pub const REFRESH: Duration = Duration::from_secs(1);

/// A little under [`REFRESH`], so a tick that lands early still samples.
const SAMPLE_EVERY: Duration = Duration::from_millis(900);

/// The settings file is looked at this often.
const SETTINGS_EVERY: Duration = Duration::from_secs(1);

/// A lost LCD is tried again this often.
const RECONNECT_EVERY: Duration = Duration::from_secs(1);

/// Loads the Background again after a Stop freed it.
pub type Loader = Box<dyn FnMut() -> Result<Box<dyn Backdrop>, PlayerError>>;

/// Opens the LCD again after the transport was lost (unplug and replug).
pub type Reconnect<T> = Box<dyn FnMut() -> Result<Lcd<T>, LcdError>>;

/// What a Stopped player shows in place of its Background.
struct Snapshot {
    image: RgbImage,
    id: u64,
}

impl Backdrop for Snapshot {
    fn frame(&mut self, _elapsed: Duration) -> (&RgbImage, u64) {
        (&self.image, self.id)
    }
}

/// The Theme the settings name, set aside while an Edit Preview plays.
struct Saved {
    renderer: Renderer,
    backdrop: Box<dyn Backdrop>,
    loader: Option<Loader>,
    unloaded: bool,
}

/// Plays one Theme on the LCD.
///
/// Each [`tick`](Self::tick) reads the signals, decides the Playback State
/// (the pure [`decide`](crate::decide) plus a debounce), applies a change,
/// and then sends a new frame only when the Background or some widget's text
/// differs from the frame the LCD already shows. Otherwise it only sends the
/// Live Mode keep-alive. Without [`with_signals`](Self::with_signals) the
/// player is always Playing.
pub struct Player<T: Transport, S: SensorSource, C: Clock> {
    lcd: Option<Lcd<T>>,
    reconnect: Option<Reconnect<T>>,
    retry_at: Duration,
    renderer: Renderer,
    backdrop: Box<dyn Backdrop>,
    loader: Option<Loader>,
    unloaded: bool,
    reload_at: Duration,
    sensors: S,
    clock: C,
    start: Duration,
    shown: Option<(u64, Vec<Sample>)>,
    /// The JPEG last sent. The 6.67" LCD goes dark on keep-alives alone, so
    /// an unchanged frame is sent again each tick (issue #16).
    last_jpeg: Option<Vec<u8>>,
    /// Widget samples and when they were taken; sensors are sampled about
    /// once a second however fast the Background changes.
    samples: Option<(Duration, Vec<Sample>)>,
    encoder: FrameEncoder,
    tap: Option<FrameTap>,
    diag: Option<Arc<DiagHub>>,
    signals: Box<dyn Signals>,
    settings: Settings,
    settings_file: Option<SettingsFile>,
    settings_checked: Option<Duration>,
    debounce: Debounce,
    mode: PlaybackState,
    reason: String,
    /// When the Background's time stopped, while it is not Playing.
    frozen_at: Option<Duration>,
    /// Time spent frozen, taken off the Background's clock on resume.
    frozen_total: Duration,
    /// A Trigger Action the user asked for (the tray's Pause): it fires like
    /// a Trigger that is always on.
    hold: Option<TriggerAction>,
    /// The next decision skips the debounce: the user asked for it.
    urgent: bool,
    /// Whether this LCD has been given the settings' brightness yet.
    backlight_set: bool,
    /// An Edit Preview in progress: it plays in place of the settings' Theme.
    preview: Option<Preview>,
    preview_host: Option<HostState>,
    preview_file: Option<PreviewFile>,
    /// The LCD's number, while Identify shows it.
    number: Option<Number>,
    report: PlayReport,
    /// Up to when `report` counts, and the Background's frame it saw last.
    counted: (Duration, Option<u64>),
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
            lcd: Some(lcd),
            reconnect: None,
            retry_at: Duration::ZERO,
            renderer,
            backdrop,
            loader: None,
            unloaded: false,
            reload_at: Duration::ZERO,
            sensors,
            clock,
            start,
            shown: None,
            last_jpeg: None,
            samples: None,
            encoder: FrameEncoder::new(),
            tap: None,
            diag: None,
            signals: Box::new(NoSignals),
            settings: Settings::default(),
            settings_file: None,
            settings_checked: None,
            debounce: Debounce::new(),
            mode: PlaybackState::Playing,
            reason: "no Trigger fired".to_owned(),
            frozen_at: None,
            frozen_total: Duration::ZERO,
            hold: None,
            urgent: false,
            backlight_set: false,
            preview: None,
            preview_host: None,
            preview_file: None,
            number: None,
            report: PlayReport::default(),
            counted: (Duration::ZERO, None),
        }
    }

    /// Writes every frame sent from now on to `tap`.
    pub fn with_tap(mut self, tap: FrameTap) -> Self {
        self.tap = Some(tap);
        self
    }

    /// Reports to `diag` after every tick.
    pub fn with_diag(mut self, diag: Arc<DiagHub>) -> Self {
        self.diag = Some(diag);
        self
    }

    /// Follows the PC through `signals` and the Triggers in the settings.
    pub fn with_signals(mut self, signals: impl Signals + 'static) -> Self {
        self.signals = Box::new(signals);
        self.configure_signals();
        self
    }

    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self.configure_signals();
        self
    }

    /// Reads the settings from `file`, and again whenever it is saved.
    pub fn with_settings_file(mut self, file: SettingsFile) -> Self {
        self.settings_file = Some(file);
        self
    }

    /// Lets a Stop free the Background: `loader` brings it back.
    pub fn with_loader(mut self, loader: Loader) -> Self {
        self.loader = Some(loader);
        self
    }

    /// Reacquires the LCD after the transport fails, instead of ending.
    pub fn with_reconnect(mut self, reconnect: Reconnect<T>) -> Self {
        self.reconnect = Some(reconnect);
        self
    }

    /// Whether the LCD is there; a lost one is tried again every second.
    pub fn is_connected(&self) -> bool {
        self.lcd.is_some()
    }

    pub fn playback_state(&self) -> PlaybackState {
        self.mode
    }

    /// Why the player is in its Playback State, as Diag says it.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Holds the player at `action` at least (the tray's Pause is
    /// `Some(Pause)`), or lets the Triggers alone decide again with `None`.
    /// The next tick follows it without waiting out the debounce.
    pub fn set_hold(&mut self, hold: Option<TriggerAction>) {
        if self.hold != hold {
            self.hold = hold;
            self.urgent = true;
        }
    }

    pub fn hold(&self) -> Option<TriggerAction> {
        self.hold
    }

    /// Plays another Theme from the next tick on, in the same Playback State.
    pub fn set_scene(
        &mut self,
        renderer: Renderer,
        backdrop: Box<dyn Backdrop>,
        loader: Option<Loader>,
    ) {
        let now = self.since_start();
        // Under a preview the new Theme waits behind it, to come back when
        // the preview ends.
        if let Some(saved) = self.preview.as_mut().and_then(|p| p.saved.as_mut()) {
            *saved = Saved {
                renderer,
                backdrop,
                loader,
                unloaded: false,
            };
            return;
        }
        self.renderer = renderer;
        self.backdrop = backdrop;
        self.loader = loader;
        self.unloaded = false;
        self.shown = None;
        self.samples = None;
        if self.mode == PlaybackState::Stopped {
            self.unload(now);
        }
    }

    /// Reads the settings file on the next tick instead of within a second:
    /// the settings window just saved it.
    pub fn reload_settings_soon(&mut self) {
        self.settings_checked = None;
    }

    /// The settings in force: the file's last good save, or the defaults.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn configure_signals(&mut self) {
        let triggers = &self.settings.triggers;
        let mut programs: Vec<String> = self
            .settings
            .app_rules
            .iter()
            .filter(|rule| rule.when == RuleWhen::Running)
            .map(|rule| program_key(&rule.program))
            .collect();
        programs.sort();
        programs.dedup();
        let needs = Needs {
            audio: triggers.audio != TriggerAction::Keep,
            programs,
        };
        self.signals.configure(&needs);
    }

    fn reload_settings(&mut self, now: Duration) {
        let due = self
            .settings_checked
            .is_none_or(|at| now.saturating_sub(at) >= SETTINGS_EVERY);
        let Some(file) = self.settings_file.as_mut().filter(|_| due) else {
            return;
        };
        self.settings_checked = Some(now);
        match file.poll() {
            Reload::Unchanged => {}
            Reload::Loaded(settings) => {
                let brightness = settings.brightness;
                let changed = brightness != self.settings.brightness;
                let relaid = settings.hide_camera_hole != self.settings.hide_camera_hole;
                if settings.rotation != self.settings.rotation {
                    self.turn_previews(settings.rotation);
                }
                self.settings = settings;
                if self.mode != PlaybackState::LcdOff {
                    if changed {
                        // A failure here is a lost LCD; reacquiring sets the level.
                        let _ = self.with_lcd(|lcd| lcd.set_backlight(brightness));
                    }
                    if changed || relaid {
                        // Brightness and the margin are in the pixels: redraw.
                        self.shown = None;
                    }
                }
                self.configure_signals();
                if let Some(diag) = &self.diag {
                    diag.set_settings("ok");
                }
            }
            Reload::Invalid(why) => {
                if let Some(diag) = &self.diag {
                    diag.set_settings(&format!("invalid, keeping the last good ones: {why}"));
                }
            }
        }
    }

    /// Runs `f` on the LCD. A transport failure drops the LCD to be reacquired
    /// when a reconnect was set up, and ends the run otherwise.
    fn with_lcd<R>(
        &mut self,
        f: impl FnOnce(&mut Lcd<T>) -> Result<R, LcdError>,
    ) -> Result<Option<R>, PlayerError> {
        let Some(lcd) = self.lcd.as_mut() else {
            return Ok(None);
        };
        match f(lcd) {
            Ok(value) => Ok(Some(value)),
            Err(err) if self.reconnect.is_some() => {
                self.lcd = None;
                self.shown = None;
                self.retry_at = self.since_start() + RECONNECT_EVERY;
                if let Some(diag) = &self.diag {
                    diag.set_lcd(&format!("disconnected: {err}"));
                }
                Ok(None)
            }
            Err(err) => Err(err.into()),
        }
    }

    fn since_start(&self) -> Duration {
        self.clock.monotonic().saturating_sub(self.start)
    }

    /// Tries to get a lost LCD back, then puts it in the state it should be in.
    fn reacquire(&mut self, now: Duration) -> Result<(), PlayerError> {
        if self.lcd.is_some() || now < self.retry_at {
            return Ok(());
        }
        let Some(reconnect) = self.reconnect.as_mut() else {
            return Ok(());
        };
        match reconnect() {
            Ok(lcd) => {
                if let Some(diag) = &self.diag {
                    let info = lcd.info();
                    let (w, h) = info.frame_size();
                    diag.set_lcd(&format!(
                        "connected model={} firmware={} frame={w}x{h}",
                        info.model, info.version
                    ));
                }
                self.lcd = Some(lcd);
                self.shown = None;
                if self.mode == PlaybackState::LcdOff {
                    self.with_lcd(Lcd::lcd_off)?;
                } else {
                    self.restore_backlight()?;
                }
            }
            Err(_) => self.retry_at = now + RECONNECT_EVERY,
        }
        Ok(())
    }

    fn restore_backlight(&mut self) -> Result<(), PlayerError> {
        let level = self.settings.brightness;
        self.with_lcd(|lcd| lcd.set_backlight(level))?;
        Ok(())
    }

    /// How fast it has played so far, and what limits it.
    pub fn report(&self) -> PlayReport {
        let mut report = self.report.clone();
        report.played += self.uncounted(self.since_start());
        report
    }

    fn count_write(&mut self, began: Duration) {
        self.report.writes += 1;
        self.report.sending += self.clock.monotonic().saturating_sub(began);
    }

    /// The time since `report` last counted, if it was spent Playing.
    fn uncounted(&self, now: Duration) -> Duration {
        if self.mode == PlaybackState::Playing && self.lcd.is_some() {
            now.saturating_sub(self.counted.0)
        } else {
            Duration::ZERO
        }
    }

    /// The Background's own time: it stands still while not Playing.
    fn media_time(&self, now: Duration) -> Duration {
        self.frozen_at
            .unwrap_or(now)
            .saturating_sub(self.frozen_total)
    }

    fn enter(&mut self, target: PlaybackState, now: Duration) -> Result<(), PlayerError> {
        let from = self.mode;
        if from == PlaybackState::LcdOff && target != PlaybackState::LcdOff {
            self.restore_backlight()?;
            self.shown = None;
        }
        if target == PlaybackState::Playing {
            if let Some(at) = self.frozen_at.take() {
                self.frozen_total += now.saturating_sub(at);
            }
        } else if self.frozen_at.is_none() {
            self.frozen_at = Some(now);
        }
        match target {
            PlaybackState::Stopped => self.unload(now),
            PlaybackState::Playing | PlaybackState::Paused => self.reload(now),
            PlaybackState::LcdOff => {
                self.number = None;
                self.with_lcd(Lcd::lcd_off)?;
            }
        }
        self.mode = target;
        Ok(())
    }

    /// Frees the Background and keeps a picture of where it was.
    fn unload(&mut self, now: Duration) {
        if self.unloaded || self.loader.is_none() {
            return;
        }
        let media = self.media_time(now);
        let (image, id) = self.backdrop.frame(media);
        let snapshot = Snapshot {
            image: image.clone(),
            id,
        };
        self.backdrop = Box::new(snapshot);
        self.unloaded = true;
    }

    /// Brings the Background back after a Stop. A failure (the Frame Cache
    /// was evicted, the file is gone) leaves the snapshot up and is tried
    /// again in a second; it never ends the player.
    fn reload(&mut self, now: Duration) {
        if !self.unloaded || now < self.reload_at {
            return;
        }
        let Some(loader) = self.loader.as_mut() else {
            return;
        };
        match loader() {
            Ok(backdrop) => {
                self.backdrop = backdrop;
                self.unloaded = false;
                self.shown = None;
            }
            Err(why) => {
                self.reload_at = now + RECONNECT_EVERY;
                if let Some(diag) = &self.diag {
                    diag.set_settings(&format!("Background not reloaded yet: {why}"));
                }
            }
        }
    }

    /// One pass: follows the PC, sends a frame if anything on it changed,
    /// else a keep-alive. Returns how long to wait before the next pass.
    pub fn tick(&mut self) -> Result<Duration, PlayerError> {
        let now = self.since_start();
        self.report.played += self.uncounted(now);
        self.counted.0 = now;
        self.reload_settings(now);
        self.reacquire(now)?;
        // The LCD keeps whatever level it was last given: set ours once.
        if !self.backlight_set && self.lcd.is_some() && self.mode != PlaybackState::LcdOff {
            self.restore_backlight()?;
            self.backlight_set = true;
        }

        let preview_wait = self.step_preview(now);
        let pc = self.signals.state();
        let mut decision = if self.preview.is_some() {
            decide_preview(&self.settings, &pc)
        } else {
            decide(&self.settings, &pc)
        };
        if let Some(hold) = self
            .hold
            .filter(|hold| *hold > decision.action && self.preview.is_none())
        {
            decision = Decision {
                action: hold,
                reason: format!("tray -> {}", hold.name()),
            };
        }
        let debounce = self.settings.debounce();
        let target = if std::mem::take(&mut self.urgent) {
            self.debounce.force(decision.state())
        } else {
            self.debounce.step(decision.state(), now, debounce)
        };
        if target == decision.state() {
            self.reason = decision.reason;
        }
        if target != self.mode {
            self.enter(target, now)?;
        } else if matches!(self.mode, PlaybackState::Playing | PlaybackState::Paused) {
            self.reload(now);
        }
        if let Some(diag) = &self.diag {
            diag.set_pc(&pc.summary());
        }
        let pending = self.debounce.pending(now, debounce);
        if let Some(wait) = self.step_number(now)? {
            return Ok(soonest([pending, preview_wait], wait));
        }

        if self.mode == PlaybackState::LcdOff {
            if let Some(diag) = &self.diag {
                diag.idle(self.mode, &self.reason);
            }
            return Ok(soonest([pending, preview_wait], REFRESH));
        }

        let due = self
            .samples
            .as_ref()
            .is_none_or(|(at, _)| now.saturating_sub(*at) >= SAMPLE_EVERY);
        if due {
            self.sensors.refresh();
            let samples = self
                .renderer
                .samples(&self.clock.local_time(), &mut self.sensors);
            self.samples = Some((now, samples));
        }
        let samples = self
            .samples
            .as_ref()
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        let media = self.media_time(now);
        let counts = self.mode == PlaybackState::Playing && self.lcd.is_some();
        if counts {
            self.report.rate = self.backdrop.rate();
        }
        if let Some(rate) = self.report.rate.filter(|_| counts) {
            let frame = Some((media.as_nanos() * u128::from(rate) / 1_000_000_000) as u64);
            if self.counted.1 != frame {
                self.counted.1 = frame;
                self.report.on_time += 1;
            }
        }
        let drawing = self.clock.monotonic();
        let (picture, id) = self.backdrop.frame(media);
        let wanted = (id, samples);
        if self.lcd.is_none() {
            if let Some(diag) = &self.diag {
                diag.idle(self.mode, &self.reason);
            }
        } else if self.shown.as_ref() == Some(&wanted) {
            let resending = self.clock.monotonic();
            let resent = match self.last_jpeg.as_deref() {
                Some(jpeg) => {
                    // Live Mode, then the frame, as `aioscreen show` does.
                    let jpeg = jpeg.to_vec();
                    self.with_lcd(|lcd| {
                        lcd.keep_alive()?;
                        lcd.send_frame(&jpeg)
                    })?
                }
                None => self.with_lcd(Lcd::keep_alive)?,
            };
            if counts {
                self.count_write(resending);
            }
            if resent.is_some() {
                if let Some(diag) = &self.diag {
                    diag.kept_alive(self.mode, &self.reason);
                }
            }
        } else {
            let image = self.renderer.draw(picture, &wanted.1);
            let image = match self.lcd.as_ref() {
                Some(lcd) => {
                    let info = lcd.info();
                    let screen = self.settings.screen(info);
                    crate::to_panel(image, info, screen, self.settings.brightness)
                }
                None => image,
            };
            let max = self.lcd.as_ref().map_or(0, |l| l.info().max_frame_bytes());
            let jpeg = self.encoder.encode(&image, max)?;
            let sending = self.clock.monotonic();
            if self.with_lcd(|lcd| lcd.send_frame(&jpeg))?.is_some() {
                if counts {
                    self.report.frames += 1;
                    self.report.drawing += sending.saturating_sub(drawing);
                    self.count_write(sending);
                }
                if let Some(tap) = &mut self.tap {
                    // A full disk must not stop the LCD; the tap is an observer.
                    let _ = tap.record(&jpeg, self.mode);
                }
                if let Some(diag) = &self.diag {
                    diag.frame_sent(self.mode, &self.reason, &wanted.1);
                }
                self.shown = Some(wanted);
                self.last_jpeg = Some(jpeg);
            }
        }
        // Only a Playing Background moves; otherwise just the widgets tick.
        let next = match self.mode {
            PlaybackState::Playing => self
                .backdrop
                .next_change(media)
                .map_or(REFRESH, |change| change.min(REFRESH)),
            _ => REFRESH,
        };
        Ok(soonest([pending, preview_wait], next))
    }

    /// Ticks and waits until `keep_going` says stop. It is asked before every
    /// tick, with the clock.
    pub fn run(&mut self, mut keep_going: impl FnMut(&C) -> bool) -> Result<(), PlayerError> {
        while keep_going(&self.clock) {
            self.step()?;
        }
        Ok(())
    }

    /// One tick, then the wait it asks for (cut short when the PC changes).
    pub fn step(&mut self) -> Result<(), PlayerError> {
        self.step_then(|_| {})
    }

    /// [`Player::step`], calling `after_tick` between the tick and the wait,
    /// so whoever shows the player's state shows it as soon as it changes.
    pub fn step_then(&mut self, after_tick: impl FnOnce(&Self)) -> Result<(), PlayerError> {
        let began = self.clock.monotonic();
        let wait = self.tick()?;
        after_tick(self);
        // Encoding and sending take time; do not add it to the interval.
        let spent = self.clock.monotonic().saturating_sub(began);
        let wait = wait.saturating_sub(spent);
        // Real signals sleep until the PC changes; scripted ones do not.
        if !self.signals.wait(wait) {
            self.clock.sleep(wait);
        }
        Ok(())
    }

    /// Turns the LCD off, as a clean quit does.
    pub fn lcd_off(&mut self) -> Result<(), PlayerError> {
        self.mode = PlaybackState::LcdOff;
        if let Some(diag) = &self.diag {
            diag.idle(self.mode, "quit");
        }
        match self.lcd.as_mut() {
            Some(lcd) => Ok(lcd.lcd_off()?),
            None => Ok(()),
        }
    }

    /// Hands the LCD and clock back, for tests to inspect. The LCD must be
    /// connected.
    pub fn into_parts(self) -> (Lcd<T>, C) {
        (self.lcd.expect("the LCD is connected"), self.clock)
    }
}

/// The shortest of `limit` and the waits that are set.
fn soonest(waits: [Option<Duration>; 2], limit: Duration) -> Duration {
    waits.into_iter().flatten().fold(limit, Duration::min)
}
