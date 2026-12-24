//! The Theme Editor's canvas: the player's own renderer drawing the document
//! being edited, on a thread of its own so a drag never waits for a frame.
//!
//! The worker draws the newest document it was given (the ones before it,
//! if a burst piled up, are skipped), at the LCD's frame size, with the same
//! Background, fonts and readings the player uses. It sends back the frame
//! and the box of every Item. The thread lives as long as the [`Canvas`]
//! handle: dropping the editor ends it and frees its fonts, readings and
//! pictures.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use aioscreen_lcd::{DeviceInfo, Screen};
use aioscreen_player::{
    encode_jpeg, load_backdrop, load_scene, mask_unseen, Backdrop, BuildProgress, Clock, FontBook,
    Renderer, Scene, SharedReadings, SystemClock, VideoOptions,
};
use aioscreen_theme::{Background, Library, Theme, WidgetKind};
use image::RgbImage;
use slint::{Rgb8Pixel, SharedPixelBuffer};

use crate::editor::{item_boxes, ItemBox};

/// One drawn state of the document.
pub struct Frame {
    pub pixels: SharedPixelBuffer<Rgb8Pixel>,
    pub boxes: Vec<ItemBox>,
    /// How many frames a still of the Background can be chosen from: more
    /// than 1 for a video or a moving GIF.
    pub frames: usize,
    /// The share of the Background's Frame Cache built so far, while one is
    /// being built; `None` inside while its length is unknown.
    pub building: Option<Option<f64>>,
}

/// What the worker needs to draw as the LCD does.
#[derive(Clone)]
pub struct CanvasEnv {
    pub library: Library,
    pub device: DeviceInfo,
    /// The margin the LCD hides ([`Settings::screen`](aioscreen_player::Settings::screen)):
    /// the canvas blacks out what the panel does not show.
    pub screen: Option<Screen>,
    pub video: VideoOptions,
    /// The readings the LCD shows: the player's, shared (see
    /// [`Engine::readings`](crate::engine::Engine::readings)).
    pub readings: SharedReadings,
}

enum Job {
    Draw(Box<Theme>, usize),
    Screen(Option<Screen>),
    /// A JPEG of the document, for the Theme picker's card.
    Picture(Box<Theme>, usize, Sender<Result<Vec<u8>, String>>),
}

pub struct Canvas {
    tx: Sender<Job>,
}

/// The size limit of a card's picture: the Vendor App's are well under it.
const PICTURE_BYTES: usize = 256 * 1024;

/// Readings and the clock move on their own: draw again this often.
const TICK: Duration = Duration::from_secs(1);

impl Canvas {
    /// Starts the worker. `on_frame` runs on its thread with each frame.
    pub fn start(env: CanvasEnv, on_frame: impl Fn(Frame) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("editor-canvas".into())
            .spawn(move || Worker::new(env).run(&rx, &on_frame))
            .expect("spawn the canvas thread");
        Self { tx }
    }

    /// Asks for a frame of `theme`, over frame `still` of a moving
    /// Background; a newer ask replaces one not drawn yet.
    pub fn draw(&self, theme: Theme, still: usize) {
        let _ = self.tx.send(Job::Draw(Box::new(theme), still));
    }

    /// The "hide camera hole" setting changed.
    pub fn set_screen(&self, screen: Option<Screen>) {
        let _ = self.tx.send(Job::Screen(screen));
    }

    /// The JPEG of `theme` the Theme picker shows, drawn now.
    pub fn picture(&self, theme: Theme, still: usize) -> Result<Vec<u8>, String> {
        let (reply, answer) = mpsc::channel();
        self.tx
            .send(Job::Picture(Box::new(theme), still, reply))
            .map_err(|_| "the canvas stopped".to_owned())?;
        answer
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "drawing the picture took too long".to_owned())?
    }
}

/// A video Background's Frame Cache being built. Dropped, with the editor or
/// for another Background, it stops ffmpeg.
struct Building {
    background: Background,
    progress: Arc<BuildProgress>,
    done: Receiver<Result<(), String>>,
}

impl Building {
    fn start(theme: &Theme, env: &CanvasEnv) -> Self {
        let progress = Arc::new(BuildProgress::new());
        let (tx, done) = mpsc::channel();
        let (theme_, library, device, video) = (
            theme.clone(),
            env.library.clone(),
            env.device.clone(),
            env.video.clone(),
        );
        let reported = Arc::clone(&progress);
        // A thread that does not start drops `tx`: the build reads as failed.
        let _ = std::thread::Builder::new()
            .name("editor-cache".into())
            .spawn(move || {
                let built =
                    Scene::prepare_reporting(&theme_, &library, &device, &video, Some(&reported));
                let _ = tx.send(built.map_err(|e| e.to_string()));
            });
        Self {
            background: theme.background.clone(),
            progress,
            done,
        }
    }
}

impl Drop for Building {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

struct Worker {
    env: CanvasEnv,
    fonts: FontBook,
    clock: SystemClock,
    /// The Background drawn under the widgets, and the Theme's it is for.
    backdrop: Option<(Background, Box<dyn Backdrop>)>,
    /// The previous picture stays until it is ready.
    building: Option<Building>,
    /// A Background that would not load, so it is not tried again.
    failed: Option<Background>,
}

impl Worker {
    fn new(env: CanvasEnv) -> Self {
        Self {
            fonts: FontBook::system(),
            clock: SystemClock::new(),
            backdrop: None,
            building: None,
            failed: None,
            env,
        }
    }

    fn run(mut self, rx: &Receiver<Job>, on_frame: &impl Fn(Frame)) {
        let mut wanted: Option<(Theme, usize)> = None;
        loop {
            let moving = wanted.as_ref().is_some_and(|(t, _)| {
                t.widgets.iter().any(|w| {
                    matches!(
                        w.kind,
                        WidgetKind::Data | WidgetKind::Progress(_) | WidgetKind::Arc(_)
                    )
                })
            });
            let wait = if self.building.is_some() {
                Some(Duration::from_millis(200))
            } else if moving {
                Some(TICK)
            } else {
                None
            };
            let job = match wait {
                Some(wait) => rx.recv_timeout(wait),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match job {
                Ok(Job::Draw(theme, still)) => {
                    wanted = Some((*theme, still));
                    while let Ok(job) = rx.try_recv() {
                        match job {
                            Job::Draw(theme, still) => wanted = Some((*theme, still)),
                            Job::Screen(screen) => self.env.screen = screen,
                            Job::Picture(theme, still, reply) => {
                                let _ = reply.send(self.picture(&theme, still));
                            }
                        }
                    }
                }
                Ok(Job::Screen(screen)) => self.env.screen = screen,
                Ok(Job::Picture(theme, still, reply)) => {
                    let was_building = self.building.is_some();
                    let _ = reply.send(self.picture(&theme, still));
                    // Drawing the picture may have taken the build's result:
                    // the window still needs a frame that says it is done.
                    if !was_building {
                        continue;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let Some((theme, still)) = &wanted else {
                continue;
            };
            let (mut image, boxes) = self.draw(theme, *still);
            if let Some(screen) = self.env.screen {
                image = mask_unseen(image, &self.env.device, screen);
            }
            on_frame(Frame {
                pixels: SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                ),
                boxes,
                frames: match &self.backdrop {
                    // The same file keeps its frames while it is placed anew.
                    Some((bg, backdrop)) if bg.media == theme.background.media => backdrop.frames(),
                    _ => 1,
                },
                building: self.building.as_ref().map(|b| b.progress.fraction()),
            });
        }
    }

    fn picture(&mut self, theme: &Theme, still: usize) -> Result<Vec<u8>, String> {
        let (image, _) = self.draw(theme, still);
        // A card must not show the black, or the old picture, that stands in.
        if theme.background.media.is_some()
            && !self
                .backdrop
                .as_ref()
                .is_some_and(|(bg, _)| *bg == theme.background)
        {
            return Err(if self.failed.as_ref() == Some(&theme.background) {
                "the Background would not load".into()
            } else {
                "the Background is still being prepared".into()
            });
        }
        encode_jpeg(&image, PICTURE_BYTES).map_err(|e| e.to_string())
    }

    /// The frame for `theme` and the box of each of its Items.
    fn draw(&mut self, theme: &Theme, still: usize) -> (RgbImage, Vec<ItemBox>) {
        let size = self.env.device.canvas_size();
        self.load_background(theme, size);
        let renderer = Renderer::new(theme, size.0, &mut self.fonts);
        let time = self.clock.local_time();
        let samples = renderer.samples(&time, &mut self.env.readings);
        let black;
        let background = match &mut self.backdrop {
            Some((_, backdrop)) => backdrop.picture_at(still),
            None => {
                black = RgbImage::new(size.0, size.1);
                &black
            }
        };
        let image = renderer.draw(background, &samples);
        let boxes = item_boxes(theme, &renderer.bounds(&samples));
        (image, boxes)
    }

    /// Makes the Background the Theme names the one under the widgets, as
    /// soon as it can be: a picture at once, a video once its Frame Cache is
    /// built (built here on a thread of its own, the old picture meanwhile).
    fn load_background(&mut self, theme: &Theme, size: (u32, u32)) {
        let wanted = &theme.background;
        if self.backdrop.as_ref().is_some_and(|(bg, _)| bg == wanted)
            || self.failed.as_ref() == Some(wanted)
        {
            // A build for a Background the document has left stops.
            self.building = None;
            return;
        }
        let moves = wanted.media.as_ref().is_some_and(|m| m.kind.moves());
        if !moves {
            self.building = None;
            match load_scene(theme, &self.env.library, size) {
                Ok(still) => self.backdrop = Some((wanted.clone(), Box::new(still))),
                Err(_) => {
                    self.backdrop = None;
                    self.failed = Some(wanted.clone());
                }
            }
            return;
        }
        if self
            .building
            .as_ref()
            .is_some_and(|b| b.background != *wanted)
        {
            self.building = None;
        }
        let building = self
            .building
            .get_or_insert_with(|| Building::start(theme, &self.env));
        match building.done.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Ok(())) => {
                self.building = None;
                match load_backdrop(
                    theme,
                    &self.env.library,
                    size,
                    self.env.device.max_frame_bytes(),
                    &self.env.video,
                ) {
                    Ok(backdrop) => self.backdrop = Some((wanted.clone(), backdrop)),
                    Err(_) => self.failed = Some(wanted.clone()),
                }
            }
            Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                self.building = None;
                self.failed = Some(wanted.clone());
            }
        }
    }
}
