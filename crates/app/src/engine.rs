//! The player, on a thread of its own. The tray and settings window talk to
//! it through [`Command`]s and read its [`Status`]; settings reach it through
//! the settings file, which it reads whenever it is saved.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use aioscreen_lcd::{DeviceInfo, Lcd, LcdError, Transport};
use aioscreen_player::diag;
use aioscreen_player::{
    DiagHub, FontBook, FrameTap, LiveSensors, PlaybackState, Player, Preparing, PreviewHost,
    PreviewStatus, Rotation, Scene, Settings, SettingsFile, SharedReadings, SystemClock,
    ThemeWatch, TriggerAction, VideoOptions,
};
use aioscreen_theme::{Library, Theme};

/// What the tray asks of the player.
#[derive(Debug)]
pub enum Command {
    /// The tray's Pause (true) and Resume (false). The wanted state lives in
    /// [`Status::held`], which the player follows each turn; this wakes it.
    Hold(bool),
    /// The settings file was just saved: read it now.
    SettingsSaved,
    /// Edit Preview: play this Theme document, which is not saved anywhere,
    /// in place of the settings' Theme. Sent again with each change to it;
    /// the player applies a few a second and shows the newest.
    Preview(Box<Theme>),
    /// End the Edit Preview: the settings' Theme and the Triggers come back.
    EndPreview,
    /// Turn the LCD off and end.
    Quit,
}

/// A Theme the LCD can play, for the tray and the Theme gallery.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeEntry {
    pub id: String,
    pub label: String,
    /// The Vendor App's picture of the Theme, when it saved one.
    pub preview: Option<PathBuf>,
    pub video: bool,
    /// When the preview picture was last written: a Theme saved in place
    /// keeps its picture's name, so this is what tells the gallery to reload it.
    pub preview_stamp: Option<std::time::SystemTime>,
    /// The Theme Editor opens it: it is drawn for the 2400x1080 canvas.
    pub editable: bool,
}

/// The canvas size the Theme Editor edits.
pub const EDITABLE_SIZE: (u32, u32) = (2400, 1080);

/// What the player is doing, for the tray.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub state: Option<PlaybackState>,
    pub reason: String,
    pub theme_id: String,
    pub theme_label: String,
    pub themes: Vec<ThemeEntry>,
    /// The tray's Pause is on.
    pub held: bool,
    /// Something the user should know: waiting for the LCD, building a
    /// Frame Cache, a Theme that would not load.
    pub note: Option<String>,
    /// The Edit Preview in progress, if any, and how far it has got.
    pub preview: Option<PreviewStatus>,
    /// The LCD, once the player has found it: the Theme Editor draws its
    /// canvas at this LCD's frame size.
    pub device: Option<DeviceInfo>,
}

pub struct Options {
    pub library: Library,
    pub settings_path: PathBuf,
    pub cache_root: PathBuf,
    pub ffmpeg: Option<PathBuf>,
    pub tap: Option<PathBuf>,
    pub diag_pipe: Option<String>,
    /// Lets `testwin --post-display` fake a sleeping display (verification).
    pub test_signals: bool,
    /// A Theme file the player previews while it exists (verification: an
    /// Edit Preview without the Theme Editor window).
    pub preview_file: Option<PathBuf>,
}

pub struct Engine {
    tx: Sender<Command>,
    waker: Arc<Mutex<Option<aioscreen_player::Waker>>>,
    status: Arc<Mutex<Status>>,
    readings: SharedReadings,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Starts the player thread. `connect` opens the LCD, at start and again
    /// after it is lost; `changed` is called (on the player thread) whenever
    /// the [`Status`] changes.
    pub fn start<T, F>(connect: F, options: Options, changed: impl Fn() + Send + 'static) -> Self
    where
        T: Transport + 'static,
        F: Fn() -> Result<Lcd<T>, LcdError> + Send + Clone + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let waker = Arc::new(Mutex::new(None));
        let readings = SharedReadings::new();
        let shared = Shared {
            readings: readings.clone(),
            status: Arc::clone(&status),
            waker: Arc::clone(&waker),
            changed: Box::new(changed),
        };
        let thread = std::thread::Builder::new()
            .name("player".into())
            .spawn(move || run(connect, options, rx, shared))
            .expect("spawn the player thread");
        Self {
            tx,
            waker,
            status,
            readings,
            thread: Some(thread),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
        if let Some(waker) = self.waker.lock().unwrap().as_ref() {
            waker.wake();
        }
    }

    /// The tray's Pause and Resume. The wanted state flips here, at once,
    /// so a second click undoes the first even before the player has seen it.
    pub fn toggle_hold(&self) -> bool {
        let held = {
            let mut status = self.status.lock().unwrap();
            status.held = !status.held;
            status.held
        };
        self.send(Command::Hold(held));
        held
    }

    /// The readings the LCD shows, for the Theme Editor's canvas to draw
    /// with: the one set of sensors is the player's.
    pub fn readings(&self) -> SharedReadings {
        self.readings.clone()
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// Starts or updates the Edit Preview with `theme`, the document as it
    /// is now.
    pub fn preview(&self, theme: Theme) {
        self.send(Command::Preview(Box::new(theme)));
    }

    /// Ends the Edit Preview.
    pub fn end_preview(&self) {
        self.send(Command::EndPreview);
    }

    /// Turns the LCD off and waits for the player to end (at most a few
    /// seconds: a Frame Cache being built is abandoned with the process).
    pub fn quit(mut self) {
        self.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !thread.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

struct Shared {
    readings: SharedReadings,
    status: Arc<Mutex<Status>>,
    waker: Arc<Mutex<Option<aioscreen_player::Waker>>>,
    changed: Box<dyn Fn() + Send>,
}

impl Shared {
    fn update(&self, f: impl FnOnce(&mut Status)) {
        let mut status = self.status.lock().unwrap();
        let before = status.clone();
        f(&mut status);
        let differs = *status != before;
        drop(status);
        if differs {
            (self.changed)();
        }
    }

    fn note(&self, note: Option<String>) {
        self.update(|s| s.note = note);
    }
}

/// The note when no Theme can be played because none fits.
fn no_theme(width: u32, height: u32) -> String {
    format!(
        "No Theme fits the LCD ({width}x{height}). Make one with New Theme, or in the Vendor App."
    )
}

/// Waits up to `wait` for a command; true when it was Quit.
fn quit_within(rx: &Receiver<Command>, wait: Duration) -> bool {
    matches!(
        rx.recv_timeout(wait),
        Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected)
    )
}

fn read_settings(path: &std::path::Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| Settings::parse(&text).ok())
        .unwrap_or_default()
}

/// The Theme the settings name, else the first that fits.
fn chosen<'a>(themes: &'a [Theme], settings: &Settings) -> Option<&'a Theme> {
    settings
        .theme
        .as_deref()
        .and_then(|id| themes.iter().find(|t| t.id == id))
        .or_else(|| themes.first())
}

fn video_options(options: &Options, settings: &Settings) -> VideoOptions {
    VideoOptions {
        rotation: Rotation::NONE,
        ffmpeg: options.ffmpeg.clone(),
        cache_root: options.cache_root.clone(),
        cache_limit_bytes: settings.cache_limit_bytes(),
        fps: settings.fps,
    }
}

fn needs_frame_cache(theme: &Theme) -> bool {
    theme
        .background
        .media
        .as_ref()
        .is_some_and(|m| m.kind.moves())
}

/// A Frame Cache being built for the Scene `wanted`.
struct Build {
    wanted: Loaded,
    done: Preparing,
}

/// What a loaded Scene was built from; a change in any of them reloads it,
/// a Theme saved on disk included.
#[derive(Clone, PartialEq)]
struct Loaded {
    theme: Theme,
    fps: u32,
    cache_limit_mb: u64,
}

/// The Theme on the LCD and the file it came from, to tell a deleted Theme
/// (file gone) from one that stopped parsing (file still there).
struct OnLcd {
    id: String,
    file: Option<PathBuf>,
}

impl OnLcd {
    fn new(library: &Library, id: &str) -> Self {
        Self {
            id: id.to_owned(),
            file: library.theme_file(id).ok(),
        }
    }

    /// Whether the Theme was deleted: `themes` no longer lists it and its
    /// file is gone, or was already when it was opened. A renamed Theme is
    /// still listed, under its id.
    fn deleted(&self, themes: &[Theme]) -> bool {
        !themes.iter().any(|t| t.id == self.id) && self.file.as_deref().is_none_or(|f| !f.exists())
    }
}

impl Loaded {
    fn is(&self, theme: &Theme, settings: &Settings) -> bool {
        self.theme == *theme
            && self.fps == settings.fps
            && self.cache_limit_mb == settings.cache_limit_mb
    }
}

fn run<T, F>(connect: F, options: Options, rx: Receiver<Command>, shared: Shared)
where
    T: Transport + 'static,
    F: Fn() -> Result<Lcd<T>, LcdError> + Send + Clone + 'static,
{
    let mut lcd = loop {
        match connect() {
            Ok(lcd) => break lcd,
            Err(why) => {
                shared.note(Some(format!("Waiting for the LCD: {why}")));
                if quit_within(&rx, Duration::from_secs(2)) {
                    return;
                }
            }
        }
    };
    shared.note(None);
    let info = lcd.info().clone();
    shared.update(|s| s.device = Some(info.clone()));
    let (w, h) = info.content_size();
    // Watched from the start, so a Theme saved while the first one loads (or
    // while none can play) is not missed.
    let waker = Arc::clone(&shared.waker);
    let watch = match ThemeWatch::start(&options.library, move || {
        if let Some(waker) = waker.lock().unwrap().as_ref() {
            waker.wake();
        }
    }) {
        Ok(watch) => Some(watch),
        Err(why) => {
            shared.note(Some(format!("Themes saved on disk need a restart: {why}")));
            None
        }
    };

    let mut fonts = FontBook::system();
    let preparing = |theme: &Theme| {
        if needs_frame_cache(theme) {
            shared.note(Some(format!(
                "Preparing \"{}\": its Frame Cache is built once per video.",
                theme.label
            )));
        }
    };
    let failed = |theme: &Theme, why: &str| {
        shared.note(Some(format!("\"{}\" would not load: {why}", theme.label)));
    };
    // After a build, so the Frame Cache is there and this is quick.
    let open = |theme: &Theme, settings: &Settings, fonts: &mut FontBook| {
        let video = video_options(&options, settings);
        let scene = Scene::open(theme, &options.library, &info, &video, fonts);
        let loaded = Loaded {
            theme: theme.clone(),
            fps: settings.fps,
            cache_limit_mb: settings.cache_limit_mb,
        };
        match &scene {
            Ok(_) => {
                shared.note(None);
                shared.update(|s| {
                    s.theme_id = theme.id.clone();
                    s.theme_label = theme.label.clone();
                });
            }
            Err(why) => failed(theme, &why.to_string()),
        }
        scene.map(|scene| (scene, loaded, OnLcd::new(&options.library, &theme.id)))
    };

    let mut themes;
    let (scene, mut loaded, mut on_lcd) = loop {
        themes = match options.library.themes_for(w, h) {
            Ok(themes) => themes,
            Err(why) => {
                shared.note(Some(format!("Cannot read the Vendor App's Themes: {why}")));
                Vec::new()
            }
        };
        shared.update(|s| s.themes = entries(&themes, &options.library));
        if themes.is_empty() && shared.status.lock().unwrap().note.is_none() {
            shared.note(Some(no_theme(w, h)));
        }
        let settings = read_settings(&options.settings_path);
        // A Theme that will not load leaves the next one to try. Its Frame Cache
        // is built off this thread, so Quit is answered while it builds.
        let mut first = None;
        for theme in chosen(&themes, &settings).into_iter().chain(themes.iter()) {
            preparing(theme);
            let build = Scene::prepare_off_thread(
                theme,
                &options.library,
                &info,
                video_options(&options, &settings),
                || {},
            );
            let result = loop {
                if let Some(result) = build.result() {
                    break result;
                }
                if quit_within(&rx, Duration::from_millis(100)) {
                    let _ = lcd.lcd_off();
                    return;
                }
            };
            match result {
                Ok(()) => {
                    if let Ok(opened) = open(theme, &settings, &mut fonts) {
                        first = Some(opened);
                        break;
                    }
                }
                Err(why) => failed(theme, &why),
            }
        }
        if let Some(opened) = first {
            break opened;
        }
        // Nothing plays: wait for a Theme to be saved, or Quit.
        loop {
            if quit_within(&rx, Duration::from_secs(1)) {
                return;
            }
            if watch.as_ref().is_some_and(ThemeWatch::take) {
                break;
            }
        }
    };

    let reconnect = connect.clone();
    let mut player = Player::new(
        lcd,
        scene.renderer,
        scene.backdrop,
        LiveSensors::start().publishing_to(shared.readings.clone()),
        SystemClock::new(),
    )
    .with_loader(scene.loader)
    .with_reconnect(Box::new(reconnect))
    .with_settings_file(SettingsFile::new(&options.settings_path))
    .with_preview_host(PreviewHost {
        rotation: Rotation::NONE,
        library: options.library.clone(),
        ffmpeg: options.ffmpeg.clone(),
        cache_root: options.cache_root.clone(),
        font_dirs: None,
    });
    if let Some(file) = &options.preview_file {
        player = player.with_preview_file(file);
    }
    #[cfg(windows)]
    match aioscreen_player::WatchedSignals::start(options.test_signals) {
        Ok(signals) => {
            *shared.waker.lock().unwrap() = Some(signals.waker());
            player = player.with_signals(signals);
        }
        Err(why) => shared.note(Some(format!(
            "Cannot watch the PC, so Triggers are off: {why}"
        ))),
    }
    if let Some(dir) = &options.tap {
        match FrameTap::create(dir, FrameTap::DEFAULT_KEEP) {
            Ok(tap) => player = player.with_tap(tap),
            Err(why) => shared.note(Some(format!("Frame Tap is off: {why}"))),
        }
    }
    let hub = options.diag_pipe.as_deref().and_then(|pipe| {
        let hub = DiagHub::new(&loaded.theme.label, &info);
        match diag::serve(Arc::clone(&hub), pipe) {
            Ok(()) => Some(hub),
            Err(why) => {
                shared.note(Some(format!("Diag is off (pipe {pipe}): {why}")));
                None
            }
        }
    });
    if let Some(hub) = &hub {
        player = player.with_diag(Arc::clone(hub));
    }

    let mut building: Option<Build> = None;
    // Some once the Theme on the LCD has been deleted: the Themes that would
    // not take its place.
    let mut replacing: Option<Vec<String>> = None;
    'run: loop {
        for command in rx.try_iter() {
            match command {
                Command::Hold(_) => {}
                Command::SettingsSaved => player.reload_settings_soon(),
                Command::Preview(theme) => player.preview(*theme),
                Command::EndPreview => player.end_preview(),
                Command::Quit => break 'run,
            }
        }
        let held = shared.status.lock().unwrap().held;
        if held != player.hold().is_some() {
            player.set_hold(held.then_some(TriggerAction::Pause));
        }
        // Published between the tick and the wait: the tray shows a change
        // as soon as the LCD does, not a wait (up to a second) later.
        let stepped = player.step_then(|player| {
            let (state, reason) = (player.playback_state(), player.reason().to_owned());
            let preview = player.preview_status();
            shared.update(|s| {
                s.state = Some(state);
                s.reason = reason;
                s.preview = preview;
            });
        });
        if let Err(why) = stepped {
            shared.note(Some(format!("The player stopped: {why}")));
            break;
        }
        // After the wait the watcher cut short, so a save starts loading now.
        // A Theme that no longer parses drops out of the list, and the Theme
        // playing stays until a good save brings it back.
        if watch.as_ref().is_some_and(ThemeWatch::take) {
            match options.library.themes_for(w, h) {
                Ok(now) => {
                    themes = now;
                    shared.update(|s| s.themes = entries(&themes, &options.library));
                    // One that would not load may now.
                    replacing = on_lcd.deleted(&themes).then(Vec::new);
                    if replacing.is_some() && themes.is_empty() {
                        shared.note(Some(no_theme(w, h)));
                    }
                    // A rename moved the file: remember where it is now.
                    if themes.iter().any(|t| t.id == on_lcd.id) {
                        on_lcd = OnLcd::new(&options.library, &on_lcd.id);
                    }
                }
                Err(why) => {
                    shared.note(Some(format!("Cannot read the Vendor App's Themes: {why}")))
                }
            }
        }
        // The settings name the Theme, the frame rate and the cache size:
        // a save that changes one loads the Scene again.
        let settings = player.settings().clone();
        // A Theme the settings name; without one (or one that is gone) the
        // Theme playing stays, so a fallback past a broken Theme sticks.
        // A deleted one does not stay: the settings' Theme, else the first
        // that fits and loads, takes its place.
        let named = settings
            .theme
            .as_deref()
            .and_then(|id| themes.iter().find(|t| t.id == id));
        let theme = match &replacing {
            Some(failed) => named
                .into_iter()
                .chain(&themes)
                .find(|t| !failed.contains(&t.id)),
            None => named.or_else(|| themes.iter().find(|t| t.id == loaded.theme.id)),
        };
        if let Some(theme) = theme {
            // The old Scene plays on while the new one's Frame Cache builds.
            // A failed load keeps it and is not retried until the settings
            // change again. Checked every frame, so nothing is cloned here.
            // Not so for a replacement: the settings may name the Theme that
            // failed to load before the one on the LCD was deleted.
            if replacing.is_none() && loaded.is(theme, &settings) {
                building = None;
                continue;
            }
            let wanted = Loaded {
                theme: theme.clone(),
                fps: settings.fps,
                cache_limit_mb: settings.cache_limit_mb,
            };
            // A build for what is no longer wanted is dropped; one of the
            // same Frame Cache waits for it (FrameCacheStore::ensure).
            if building.as_ref().is_some_and(|b| b.wanted != wanted) {
                building = None;
            }
            if building.is_none() {
                preparing(theme);
                let waker = shared.waker.lock().unwrap().clone();
                building = Some(Build {
                    done: Scene::prepare_off_thread(
                        theme,
                        &options.library,
                        &info,
                        video_options(&options, &settings),
                        move || {
                            if let Some(waker) = waker {
                                waker.wake();
                            }
                        },
                    ),
                    wanted: wanted.clone(),
                });
            }
            // A Theme with nothing to build is done at once and plays now.
            if let Some(result) = building.as_ref().and_then(|b| b.done.result()) {
                building = None;
                match result {
                    Ok(()) => {
                        if let Ok((scene, now, opened)) = open(theme, &settings, &mut fonts) {
                            player.set_scene(scene.renderer, scene.backdrop, Some(scene.loader));
                            if let Some(hub) = &hub {
                                hub.set_theme(&theme.label);
                            }
                            loaded = now;
                            on_lcd = opened;
                            replacing = None;
                        } else {
                            if let Some(failed) = &mut replacing {
                                failed.push(theme.id.clone());
                            }
                            loaded = wanted;
                        }
                    }
                    Err(why) => {
                        failed(theme, &why);
                        if let Some(tried) = &mut replacing {
                            tried.push(theme.id.clone());
                        }
                        loaded = wanted;
                    }
                }
            }
        }
    }
    let _ = player.lcd_off();
    shared.update(|s| s.state = Some(PlaybackState::LcdOff));
}

/// The tray's and the gallery's view of `themes`.
fn entries(themes: &[Theme], library: &Library) -> Vec<ThemeEntry> {
    themes
        .iter()
        .map(|t| ThemeEntry {
            id: t.id.clone(),
            label: t.label.clone(),
            preview: t
                .preview
                .as_deref()
                .map(|p| library.media_path(p))
                .filter(|p| p.is_file()),
            video: t.background.media.as_ref().is_some_and(|m| m.kind.moves()),
            preview_stamp: t
                .preview
                .as_deref()
                .and_then(|p| std::fs::metadata(library.media_path(p)).ok())
                .and_then(|m| m.modified().ok()),
            editable: (t.width, t.height) == EDITABLE_SIZE,
        })
        .collect()
}
