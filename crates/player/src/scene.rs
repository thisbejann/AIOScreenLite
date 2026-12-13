//! A Theme made ready to play: its renderer, its Background, and the loader
//! that brings the Background back after a Stop.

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
            Box::new(move || load_backdrop(&theme, &library, frame_size, max_bytes, &video))
        };
        Ok(Self {
            renderer: Renderer::new(theme, frame_size.0, fonts),
            backdrop,
            loader,
        })
    }
}
