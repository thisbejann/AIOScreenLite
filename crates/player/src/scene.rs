//! A Theme made ready to play: its renderer, its Background, and the loader
//! that brings the Background back after a Stop.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use aioscreen_lcd::DeviceInfo;
use aioscreen_theme::{Library, Theme};

use crate::backdrop::load_backdrop_reporting;
use crate::frame_cache::BuildProgress;
use crate::{load_backdrop, Backdrop, FontBook, Loader, PlayerError, Renderer, VideoOptions};

pub struct Scene {
    pub renderer: Renderer,
    pub backdrop: Box<dyn Backdrop>,
    pub loader: Loader,
}

impl Scene {
    /// The slow part of [`Scene::open`]: building the Frame Cache a video
    /// Background needs. It runs on any thread, so the player keeps playing
    /// (and following Triggers) meanwhile; `open` then finds the cache built.
    pub fn prepare(
        theme: &Theme,
        library: &Library,
        info: &DeviceInfo,
        video: &VideoOptions,
    ) -> Result<(), PlayerError> {
        Self::prepare_reporting(theme, library, info, video, None)
    }

    /// [`Scene::prepare`], telling `progress` how far the build gets.
    pub fn prepare_reporting(
        theme: &Theme,
        library: &Library,
        info: &DeviceInfo,
        video: &VideoOptions,
        progress: Option<&BuildProgress>,
    ) -> Result<(), PlayerError> {
        load_backdrop_reporting(
            theme,
            library,
            info.canvas_size(),
            info.max_frame_bytes(),
            video,
            progress,
        )
        .map(drop)
    }

    /// [`Scene::prepare`] on a thread of its own, when `theme` has a Frame
    /// Cache to build: a video of minutes takes ffmpeg a while, and the
    /// player must keep sending keep-alives and answering Quit meanwhile.
    /// `done` runs once the result can be read, to wake the player.
    pub fn prepare_off_thread(
        theme: &Theme,
        library: &Library,
        info: &DeviceInfo,
        video: VideoOptions,
        done: impl FnOnce() + Send + 'static,
    ) -> Preparing {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(BuildProgress::unmeasured());
        let preparing = Preparing(rx, Arc::clone(&progress));
        if !theme
            .background
            .media
            .as_ref()
            .is_some_and(|m| m.kind.moves())
        {
            // Nothing to build: `open` loads the Background itself.
            let _ = tx.send(Ok(()));
            return preparing;
        }
        let (theme, library, info) = (theme.clone(), library.clone(), info.clone());
        std::thread::Builder::new()
            .name("frame-cache".into())
            .spawn(move || {
                let progress = Some(progress.as_ref());
                let built = Self::prepare_reporting(&theme, &library, &info, &video, progress);
                let _ = tx.send(built.map_err(|e| e.to_string()));
                done();
            })
            .expect("spawn the Frame Cache thread");
        preparing
    }

    /// Loads `theme` for the LCD that `info` describes. A video Background
    /// builds its Frame Cache first if it has none.
    pub fn open(
        theme: &Theme,
        library: &Library,
        info: &DeviceInfo,
        video: &VideoOptions,
        fonts: &mut FontBook,
    ) -> Result<Self, PlayerError> {
        let frame_size = info.canvas_size();
        let max_bytes = info.max_frame_bytes();
        let backdrop = load_backdrop(theme, library, frame_size, max_bytes, video)?;
        let loader: Loader = {
            let (theme, library, video) = (theme.clone(), library.clone(), video.clone());
            let hold = backdrop.cache_hold();
            Box::new(move || {
                // Held as long as the Scene, so a Stop does not lose the cache.
                let _held = &hold;
                load_backdrop(&theme, &library, frame_size, max_bytes, &video)
            })
        };
        Ok(Self {
            renderer: Renderer::new(theme, frame_size.0, fonts).turned(video.rotation),
            backdrop,
            loader,
        })
    }
}

/// A [`Scene::prepare_off_thread`] under way. Dropping it ends the build, so
/// turning a fan degree by degree does not leave a queue of videos to turn.
pub struct Preparing(Receiver<Result<(), String>>, Arc<BuildProgress>);

impl Drop for Preparing {
    fn drop(&mut self) {
        self.1.cancel();
    }
}

impl Preparing {
    /// The build's result, once it is done; then [`Scene::open`] is quick.
    pub fn result(&self) -> Option<Result<(), String>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("building its Frame Cache failed".into())),
        }
    }
}
