//! The player, on a thread of its own. The tray and settings window talk to
//! it through [`Command`]s and read its [`Status`]; settings reach it through
//! the settings file, which it reads whenever it is saved.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use aioscreen_lcd::{DeviceInfo, Lcd, LcdError, Transport};
use aioscreen_player::diag;
use aioscreen_player::{
    DiagHub, FontBook, FrameTap, LiveSensors, PlaybackState, Player, Scene, Settings, SettingsFile,
    SystemClock, ThemeWatch, TriggerAction, VideoOptions,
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
}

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
}

pub struct Engine {
    tx: Sender<Command>,
    waker: Arc<Mutex<Option<aioscreen_player::Waker>>>,
    status: Arc<Mutex<Status>>,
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
        let shared = Shared {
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

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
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

/// Builds `theme`'s Frame Cache, if it needs one, on a thread of its own:
/// a video of minutes takes ffmpeg a while, and the player must keep
/// sending keep-alives, following Triggers and answering Quit meanwhile.
/// `waker` cuts the player's wait short when the build is done: the result
/// is sent first, so the woken player finds it.
fn start_build(
    theme: &Theme,
    library: &Library,
    info: &DeviceInfo,
    video: VideoOptions,
    waker: Option<aioscreen_player::Waker>,
) -> Receiver<Result<(), String>> {
    let (tx, rx) = mpsc::channel();
    if !needs_frame_cache(theme) {
        // Nothing to build: `open` loads the Background itself.
        let _ = tx.send(Ok(()));
        return rx;
    }
    let (theme, library, info) = (theme.clone(), library.clone(), info.clone());
    std::thread::Builder::new()
        .name("frame-cache".into())
        .spawn(move || {
            let built = Scene::prepare(&theme, &library, &info, &video).map_err(|e| e.to_string());
            let _ = tx.send(built);
            if let Some(waker) = waker {
                waker.wake();
            }
        })
        .expect("spawn the Frame Cache thread");
    rx
}

/// A build's result, once it is done.
fn built(done: &Receiver<Result<(), String>>) -> Option<Result<(), String>> {
    match done.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("building its Frame Cache failed".into())),
    }
}

/// A Frame Cache being built for the Scene `wanted`.
struct Build {
    wanted: Loaded,
    done: Receiver<Result<(), String>>,
}

/// What a loaded Scene was built from; a change in any of them reloads it,
/// a Theme saved on disk included.
#[derive(Clone, PartialEq)]
struct Loaded {
    theme: Theme,
    fps: u32,
    cache_limit_mb: u64,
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
    let (w, h) = info.content_size();
    let mut themes = match options.library.themes_for(w, h) {
        Ok(themes) if !themes.is_empty() => themes,
        Ok(_) => {
            shared.note(Some(format!(
                "No Theme fits the LCD ({w}x{h}). Make one in the Vendor App."
            )));
            while !quit_within(&rx, Duration::from_secs(3600)) {}
            return;
        }
        Err(why) => {
            shared.note(Some(format!("Cannot read the Vendor App's Themes: {why}")));
            while !quit_within(&rx, Duration::from_secs(3600)) {}
            return;
        }
    };
    shared.update(|s| s.themes = entries(&themes, &options.library));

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
        scene.map(|scene| (scene, loaded))
    };

    let settings = read_settings(&options.settings_path);
    // A Theme that will not load leaves the next one to try. Its Frame Cache
    // is built off this thread, so Quit is answered while it builds.
    let mut first = None;
    for theme in chosen(&themes, &settings).into_iter().chain(themes.iter()) {
        preparing(theme);
        let build = start_build(
            theme,
            &options.library,
            &info,
            video_options(&options, &settings),
            None,
        );
        let result = loop {
            if let Some(result) = built(&build) {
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
    let Some((scene, mut loaded)) = first else {
        while !quit_within(&rx, Duration::from_secs(3600)) {}
        return;
    };

    let reconnect = connect.clone();
    let mut player = Player::new(
        lcd,
        scene.renderer,
        scene.backdrop,
        LiveSensors::start(),
        SystemClock::new(),
    )
    .with_loader(scene.loader)
    .with_reconnect(Box::new(reconnect))
    .with_settings_file(SettingsFile::new(&options.settings_path));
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

    let mut building: Option<Build> = None;
    'run: loop {
        for command in rx.try_iter() {
            match command {
                Command::Hold(_) => {}
                Command::SettingsSaved => player.reload_settings_soon(),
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
            shared.update(|s| {
                s.state = Some(state);
                s.reason = reason;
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
        let named = settings
            .theme
            .as_deref()
            .and_then(|id| themes.iter().find(|t| t.id == id));
        let theme = named.or_else(|| themes.iter().find(|t| t.id == loaded.theme.id));
        if let Some(theme) = theme {
            let wanted = Loaded {
                theme: theme.clone(),
                fps: settings.fps,
                cache_limit_mb: settings.cache_limit_mb,
            };
            // The old Scene plays on while the new one's Frame Cache builds.
            // A failed load keeps it and is not retried until the settings
            // change again.
            if wanted == loaded {
                building = None;
                continue;
            }
            // A build for what is no longer wanted is dropped, except one
            // writing the very Frame Cache the new one needs (same Background
            // and frame rate): two builds of one cache share its build folder.
            if let Some(stale) = building.as_ref().filter(|b| b.wanted != wanted) {
                let same_cache = stale.wanted.theme.background == wanted.theme.background
                    && stale.wanted.fps == wanted.fps;
                if built(&stale.done).is_some() || !same_cache {
                    building = None;
                } else {
                    continue;
                }
            }
            if building.is_none() {
                preparing(theme);
                let waker = shared.waker.lock().unwrap().clone();
                building = Some(Build {
                    done: start_build(
                        theme,
                        &options.library,
                        &info,
                        video_options(&options, &settings),
                        waker,
                    ),
                    wanted: wanted.clone(),
                });
            }
            // A Theme with nothing to build is done at once and plays now.
            if let Some(result) = building.as_ref().and_then(|b| built(&b.done)) {
                building = None;
                match result {
                    Ok(()) => {
                        if let Ok((scene, now)) = open(theme, &settings, &mut fonts) {
                            player.set_scene(scene.renderer, scene.backdrop, Some(scene.loader));
                            if let Some(hub) = &hub {
                                hub.set_theme(&theme.label);
                            }
                            loaded = now;
                        } else {
                            loaded = wanted;
                        }
                    }
                    Err(why) => {
                        failed(theme, &why);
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
        })
        .collect()
}
