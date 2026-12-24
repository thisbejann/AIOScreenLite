//! Edit Preview: the player plays a Theme document nobody has saved, and
//! follows it as it changes, until told to end.
//!
//! The Theme Editor sends each state of the document it is editing. They are
//! applied at most [`PREVIEW_EVERY`] apart, the newest of a burst winning.
//! While previewing, the policy answers only to the display sleeping; ending
//! puts the settings' Theme and the normal policy back.
//!
//! An edit that keeps the Background draws only new widgets over the Background
//! already loaded. A new Background is loaded first, a video's Frame Cache on
//! a thread of its own, and the previous frame stays up until it is ready.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use aioscreen_lcd::{DeviceInfo, Transport};
use aioscreen_theme::{parse_theme, Background, Library, Theme};

use super::{Loader, Player, Saved};
use crate::frame_cache::BuildProgress;
use crate::{Clock, FontBook, Renderer, Rotation, Scene, SensorSource, Settings, VideoOptions};

/// Preview updates are applied no closer together than this: a few a second.
pub const PREVIEW_EVERY: Duration = Duration::from_millis(250);

/// A Frame Cache build is looked at this often.
const BUILD_POLL: Duration = Duration::from_millis(100);

/// The developer's preview file is not read past this size (a Theme is tens
/// of kilobytes).
const MAX_PREVIEW_FILE: u64 = 8 * 1024 * 1024;

/// The developer's preview file is looked at this often.
const FILE_POLL: Duration = Duration::from_millis(250);

/// What the player needs to make a Scene of a Theme it was handed: where the
/// Themes' media are, and how to build a Frame Cache.
#[derive(Clone, Debug)]
pub struct PreviewHost {
    pub library: Library,
    pub ffmpeg: Option<PathBuf>,
    pub cache_root: PathBuf,
    /// How the LCD's picture is turned.
    pub rotation: Rotation,
    /// Where to look for fonts; `None` is the Windows font folders.
    pub font_dirs: Option<Vec<PathBuf>>,
}

/// Where the preview is, for the tray and for Diag.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewStatus {
    /// The previewed document's label.
    pub label: String,
    pub phase: PreviewPhase,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreviewPhase {
    /// Asked for, not on the LCD yet.
    Pending,
    Showing,
    /// A new video Background's Frame Cache is being built; the share done
    /// when ffmpeg has said how long the video is. The previous frame stays.
    Building(Option<f64>),
    /// The document could not be shown; the previous frame stays.
    Failed(String),
}

impl PreviewStatus {
    /// One line for Diag.
    pub fn describe(&self) -> String {
        let label = &self.label;
        match &self.phase {
            PreviewPhase::Pending => format!("pending \"{label}\""),
            PreviewPhase::Showing => format!("showing \"{label}\""),
            PreviewPhase::Building(Some(share)) => {
                format!("building \"{label}\" {:.0}%", share * 100.0)
            }
            PreviewPhase::Building(None) => format!("building \"{label}\""),
            PreviewPhase::Failed(why) => format!("failed \"{label}\": {why}"),
        }
    }
}

/// A [`PreviewHost`] made ready: the LCD it is for and the fonts, which are
/// found on first use.
pub(super) struct HostState {
    host: PreviewHost,
    info: DeviceInfo,
    fonts: Option<FontBook>,
}

impl HostState {
    pub(super) fn new(host: PreviewHost, info: DeviceInfo) -> Self {
        Self {
            host,
            info,
            fonts: None,
        }
    }

    /// How this host builds a Frame Cache under `settings`.
    fn video(&self, settings: &Settings) -> VideoOptions {
        VideoOptions {
            ffmpeg: self.host.ffmpeg.clone(),
            cache_root: self.host.cache_root.clone(),
            cache_limit_bytes: settings.cache_limit_bytes(),
            fps: settings.fps,
            rotation: self.host.rotation,
        }
    }

    fn open(&mut self, theme: &Theme, video: &VideoOptions) -> Result<Scene, crate::PlayerError> {
        let dirs = &self.host.font_dirs;
        let fonts = self.fonts.get_or_insert_with(|| font_book(dirs));
        Scene::open(theme, &self.host.library, &self.info, video, fonts)
    }

    /// The fonts, found on first use.
    fn fonts(&mut self) -> &mut FontBook {
        let dirs = &self.host.font_dirs;
        self.fonts.get_or_insert_with(|| font_book(dirs))
    }
}

fn font_book(dirs: &Option<Vec<PathBuf>>) -> FontBook {
    match dirs {
        Some(dirs) => FontBook::new(dirs.clone()),
        None => FontBook::system(),
    }
}

/// The preview in progress.
pub(super) struct Preview {
    label: String,
    /// The newest document asked for and not yet on the LCD.
    wanted: Option<Theme>,
    applied_at: Option<Duration>,
    /// The Background the player's scene is drawing, once it is the preview's.
    shown_bg: Option<Background>,
    /// The settings' scene, kept while the preview's is in its place.
    pub(super) saved: Option<Saved>,
    build: Option<Build>,
    failure: Option<String>,
    /// The Background of the newest document asked for.
    latest_bg: Option<Background>,
    /// A Background whose Frame Cache failed to build: it is not tried
    /// again until the document changes its Background.
    failed_bg: Option<Background>,
}

struct Build {
    theme: Theme,
    /// How the build was made, so opening its result finds the cache it
    /// built even if the settings changed meanwhile.
    video: VideoOptions,
    progress: Arc<BuildProgress>,
    done: Receiver<Result<(), String>>,
}

/// The developer's way in: a Theme JSON file that is previewed while it
/// exists and follows its saves.
pub(super) struct PreviewFile {
    path: PathBuf,
    seen: Option<(SystemTime, u64)>,
    checked: Option<Duration>,
}

impl PreviewFile {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            seen: None,
            checked: None,
        }
    }
}

fn moves(theme: &Theme) -> bool {
    theme
        .background
        .media
        .as_ref()
        .is_some_and(|m| m.kind.moves())
}

impl<T: Transport, S: SensorSource, C: Clock> Player<T, S, C> {
    /// Lets the player preview Themes it is handed. Without it, a preview
    /// is asked for in vain and reports why.
    pub fn with_preview_host(mut self, host: PreviewHost) -> Self {
        if let Some(lcd) = &self.lcd {
            self.preview_host = Some(HostState::new(host, lcd.info().clone()));
        }
        self
    }

    /// The settings turned the LCD: the next edit is drawn turned, over a
    /// Background loaded again to match.
    pub(super) fn turn_previews(&mut self, rotation: Rotation) {
        if let Some(host) = &mut self.preview_host {
            host.host.rotation = rotation;
        }
        if let Some(preview) = &mut self.preview {
            preview.shown_bg = None;
        }
    }

    /// Previews the Theme document in the file at `path` while it exists,
    /// and again each time it is saved (a developer's way to drive an Edit
    /// Preview without the Theme Editor). Needs a [preview host](Self::with_preview_host).
    pub fn with_preview_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.preview_file = Some(PreviewFile::new(path.into()));
        self
    }

    /// Plays `theme` in place of the settings' Theme from the next update
    /// on, and each state sent after it, at most [`PREVIEW_EVERY`] apart.
    pub fn preview(&mut self, theme: Theme) {
        let first = self.preview.is_none();
        let preview = self.preview.get_or_insert_with(|| Preview {
            label: String::new(),
            wanted: None,
            applied_at: None,
            shown_bg: None,
            saved: None,
            build: None,
            failure: None,
            latest_bg: None,
            failed_bg: None,
        });
        preview.label.clone_from(&theme.label);
        preview.latest_bg = Some(theme.background.clone());
        if preview.failed_bg.as_ref() != Some(&theme.background) {
            preview.failure = None;
        }
        preview.wanted = Some(theme);
        if first {
            // Triggers stop counting at once.
            self.urgent = true;
        }
        self.report_preview();
    }

    /// Ends the preview: the settings' Theme and the normal policy come
    /// back on the next tick. A Frame Cache still building is left to finish
    /// (the next preview of that Background finds it ready).
    pub fn end_preview(&mut self) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        // A build nobody wants any more stops.
        if let Some(build) = &preview.build {
            build.progress.cancel();
        }
        if let Some(saved) = preview.saved {
            self.restore(saved);
            if self.mode == crate::PlaybackState::Stopped {
                let now = self.since_start();
                self.unload(now);
            }
        }
        self.urgent = true;
        self.report_preview();
    }

    /// Whether the LCD is playing a previewed document, or waiting to.
    pub fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    pub fn preview_status(&self) -> Option<PreviewStatus> {
        let preview = self.preview.as_ref()?;
        let building = preview
            .build
            .as_ref()
            .filter(|b| Some(&b.theme.background) == preview.latest_bg.as_ref());
        let phase = if let Some(build) = building {
            PreviewPhase::Building(build.progress.fraction())
        } else if let Some(why) = &preview.failure {
            PreviewPhase::Failed(why.clone())
        } else if preview.applied_at.is_some() {
            PreviewPhase::Showing
        } else {
            PreviewPhase::Pending
        };
        Some(PreviewStatus {
            label: preview.label.clone(),
            phase,
        })
    }

    fn report_preview(&self) {
        if let Some(diag) = &self.diag {
            let text = self
                .preview_status()
                .map_or_else(|| "off".to_owned(), |status| status.describe());
            diag.set_preview(&text);
        }
    }

    /// Puts a scene set aside by [`Player::swap_scene`] back.
    pub(super) fn restore(&mut self, saved: Saved) {
        self.swap_scene(saved.renderer, saved.backdrop, saved.loader);
        self.unloaded = saved.unloaded;
    }

    /// Puts a scene in play and returns the one it replaced.
    fn swap_scene(
        &mut self,
        renderer: Renderer,
        backdrop: Box<dyn crate::Backdrop>,
        loader: Option<Loader>,
    ) -> Saved {
        let old = Saved {
            renderer: std::mem::replace(&mut self.renderer, renderer),
            backdrop: std::mem::replace(&mut self.backdrop, backdrop),
            loader: std::mem::replace(&mut self.loader, loader),
            unloaded: std::mem::replace(&mut self.unloaded, false),
        };
        self.shown = None;
        self.samples = None;
        old
    }

    /// The preview's part of a tick: reads the developer's file, finishes a
    /// Frame Cache build, applies the newest document if its turn has come.
    /// Returns how soon it wants another tick.
    pub(super) fn step_preview(&mut self, now: Duration) -> Option<Duration> {
        self.poll_preview_file(now);
        let file_wait = self.preview_file.as_ref().map(|_| FILE_POLL);
        let Some(mut preview) = self.preview.take() else {
            return file_wait;
        };
        let wait = self.run_preview(&mut preview, now);
        self.preview = Some(preview);
        self.report_preview();
        match (wait, file_wait) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn run_preview(&mut self, preview: &mut Preview, now: Duration) -> Option<Duration> {
        if let Some(build) = preview.build.take() {
            let result = match build.done.try_recv() {
                Err(TryRecvError::Empty) => {
                    preview.build = Some(build);
                    None
                }
                Ok(result) => Some((build, result)),
                Err(TryRecvError::Disconnected) => {
                    Some((build, Err("building the Frame Cache failed".to_owned())))
                }
            };
            if let Some((build, result)) = result {
                self.finish_build(preview, build, result, now);
            }
        }
        // A build for a Background the document has left is not waited out.
        if let (Some(build), Some(wanted)) = (&preview.build, &preview.wanted) {
            if build.theme.background != wanted.background {
                build.progress.cancel();
            }
        }
        let building = preview.build.is_some().then_some(BUILD_POLL);
        let Some(theme) = preview.wanted.as_ref() else {
            return building;
        };
        if preview.shown_bg.as_ref() == Some(&theme.background) {
            // Only the widgets changed: wait out the rate limit, then draw.
            if let Some(left) = rate_limit(preview, now) {
                return Some(building.map_or(left, |b| b.min(left)));
            }
            let theme = preview.wanted.take().expect("checked above");
            self.redraw_preview(preview, &theme, now);
            return building;
        }
        if preview.failed_bg.as_ref() == Some(&theme.background) {
            preview.wanted = None;
            return building;
        }
        let theme = theme.clone();
        if moves(&theme) {
            // One build at a time.
            if preview.build.is_some() {
                return building;
            }
            self.start_build(preview, theme);
            return Some(BUILD_POLL);
        }
        // A picture needs no build, whatever is building for another video.
        if let Some(left) = rate_limit(preview, now) {
            return Some(left);
        }
        preview.wanted = None;
        self.open_preview(preview, &theme, None, now);
        building
    }

    /// Takes a finished Frame Cache build: the newest edit goes in with the
    /// Background if it kept it; if the Background changed again meanwhile,
    /// the cache is just kept for later.
    fn finish_build(
        &mut self,
        preview: &mut Preview,
        build: Build,
        result: Result<(), String>,
        now: Duration,
    ) {
        match result {
            Ok(()) => match preview.wanted.take() {
                Some(wanted) if wanted.background == build.theme.background => {
                    self.open_preview(preview, &wanted, Some(build.video), now);
                }
                Some(wanted) => preview.wanted = Some(wanted),
                // Nothing wanted now: the document went back to what is
                // already shown.
                None => {}
            },
            // Stopped on purpose, for a document that moved on.
            Err(_) if build.progress.is_cancelled() => {}
            Err(why) => {
                preview.failure = Some(why);
                // Not tried again until the document changes Background.
                preview.failed_bg = Some(build.theme.background.clone());
                if preview
                    .wanted
                    .as_ref()
                    .is_some_and(|w| w.background == build.theme.background)
                {
                    preview.wanted = None;
                }
            }
        }
    }

    /// Draws `theme`'s widgets over the Background already in play.
    fn redraw_preview(&mut self, preview: &mut Preview, theme: &Theme, now: Duration) {
        let Some(host) = self.preview_host.as_mut() else {
            return;
        };
        let (width, _) = host.info.canvas_size();
        let rotation = host.host.rotation;
        self.renderer = Renderer::new(theme, width, host.fonts()).turned(rotation);
        self.shown = None;
        self.samples = None;
        preview.applied_at = Some(now);
        preview.failure = None;
    }

    /// Loads `theme` whole and puts it in play. A failure leaves the
    /// previous frame up and is reported.
    fn open_preview(
        &mut self,
        preview: &mut Preview,
        theme: &Theme,
        video: Option<VideoOptions>,
        now: Duration,
    ) {
        let Some(host) = self.preview_host.as_mut() else {
            preview.failure = Some("this player cannot preview".to_owned());
            return;
        };
        // A finished build is opened as it was built: opening it can never
        // start a build of its own on this thread.
        let video = video.unwrap_or_else(|| host.video(&self.settings));
        match host.open(theme, &video) {
            Ok(scene) => {
                let old = self.swap_scene(scene.renderer, scene.backdrop, Some(scene.loader));
                if preview.saved.is_none() {
                    preview.saved = Some(old);
                }
                preview.shown_bg = Some(theme.background.clone());
                preview.applied_at = Some(now);
                preview.failure = None;
                preview.failed_bg = None;
                if self.mode == crate::PlaybackState::Stopped {
                    self.unload(now);
                }
            }
            Err(why) => preview.failure = Some(why.to_string()),
        }
    }

    /// Builds the Frame Cache `theme` needs on a thread of its own.
    fn start_build(&mut self, preview: &mut Preview, theme: Theme) {
        let Some(host) = self.preview_host.as_ref() else {
            preview.failure = Some("this player cannot preview".to_owned());
            preview.wanted = None;
            return;
        };
        preview.wanted = Some(theme.clone());
        let video = host.video(&self.settings);
        let video_for_build = video.clone();
        let (library, info) = (host.host.library.clone(), host.info.clone());
        let progress = Arc::new(BuildProgress::new());
        let (tx, done) = mpsc::channel();
        let (for_thread, reported) = (theme.clone(), Arc::clone(&progress));
        let spawned = std::thread::Builder::new()
            .name("preview-cache".into())
            .spawn(move || {
                let built =
                    Scene::prepare_reporting(&for_thread, &library, &info, &video, Some(&reported))
                        .map_err(|e| e.to_string());
                let _ = tx.send(built);
            });
        match spawned {
            Ok(_) => {
                preview.build = Some(Build {
                    theme,
                    video: video_for_build,
                    progress,
                    done,
                })
            }
            Err(why) => {
                preview.failure = Some(format!("cannot start the Frame Cache build: {why}"));
                preview.wanted = None;
            }
        }
    }

    /// Follows the developer's preview file.
    fn poll_preview_file(&mut self, now: Duration) {
        let Some(file) = self.preview_file.as_mut() else {
            return;
        };
        if file
            .checked
            .is_some_and(|at| now.saturating_sub(at) < FILE_POLL)
        {
            return;
        }
        file.checked = Some(now);
        let path = file.path.clone();
        let stamp = std::fs::metadata(&path)
            .ok()
            .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        if stamp == file.seen {
            return;
        }
        match stamp {
            None => {
                file.seen = None;
                self.end_preview();
            }
            Some(stamp) if stamp.1 > MAX_PREVIEW_FILE => {
                if let Some(diag) = &self.diag {
                    diag.set_preview(&format!("{} is too big to be a Theme", path.display()));
                }
            }
            Some(stamp) => {
                let theme = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|text| parse_theme(&text).map_err(|e| e.to_string()));
                match theme {
                    Ok(theme) => {
                        if let Some(file) = self.preview_file.as_mut() {
                            file.seen = Some(stamp);
                        }
                        self.preview(theme);
                    }
                    // Half written, most likely: the next save is looked at.
                    Err(why) => {
                        if let Some(diag) = &self.diag {
                            diag.set_preview(&format!("cannot read {}: {why}", path.display()));
                        }
                    }
                }
            }
        }
    }
}

/// How long until the next update may be applied, or `None` when it may.
fn rate_limit(preview: &Preview, now: Duration) -> Option<Duration> {
    let since = now.saturating_sub(preview.applied_at?);
    (since < PREVIEW_EVERY).then(|| PREVIEW_EVERY - since)
}
