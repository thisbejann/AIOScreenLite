//! The Theme Editor's canvas: the player's own renderer drawing the document
//! being edited, on a thread of its own so a drag never waits for a frame.
//!
//! The worker draws the newest document it was given (the ones before it,
//! if a burst piled up, are skipped), at the LCD's frame size, with the same
//! Background, fonts and readings the player uses. It sends back the frame
//! and the box of every Item. The thread lives as long as the [`Canvas`]
//! handle: dropping the editor ends it and frees its fonts, readings and
//! pictures.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use aioscreen_lcd::DeviceInfo;
use aioscreen_player::{
    encode_jpeg, load_backdrop, load_scene, Backdrop, Clock, FontBook, LiveSensors, NoSensors,
    Preparing, Renderer, Scene, SensorSource, SystemClock, VideoOptions,
};
use aioscreen_theme::{Background, Library, Theme, WidgetKind};
use image::RgbImage;
use slint::{Rgb8Pixel, SharedPixelBuffer};

use crate::editor::{item_boxes, ItemBox};

/// One drawn state of the document.
pub struct Frame {
    pub pixels: SharedPixelBuffer<Rgb8Pixel>,
    pub boxes: Vec<ItemBox>,
}

/// What the worker needs to draw as the LCD does.
#[derive(Clone)]
pub struct CanvasEnv {
    pub library: Library,
    pub device: DeviceInfo,
    pub video: VideoOptions,
}

enum Job {
    Draw(Box<Theme>),
    /// A JPEG of the document, for the Theme picker's card.
    Picture(Box<Theme>, Sender<Result<Vec<u8>, String>>),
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

    /// Asks for a frame of `theme`; a newer ask replaces one not drawn yet.
    pub fn draw(&self, theme: Theme) {
        let _ = self.tx.send(Job::Draw(Box::new(theme)));
    }

    /// The JPEG of `theme` the Theme picker shows, drawn now.
    pub fn picture(&self, theme: Theme) -> Result<Vec<u8>, String> {
        let (reply, answer) = mpsc::channel();
        self.tx
            .send(Job::Picture(Box::new(theme), reply))
            .map_err(|_| "the canvas stopped".to_owned())?;
        answer
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "drawing the picture took too long".to_owned())?
    }
}

struct Worker {
    env: CanvasEnv,
    fonts: FontBook,
    clock: SystemClock,
    /// Started after the first frame, which does not wait for it.
    sensors: Option<LiveSensors>,
    refreshed: Option<Instant>,
    /// The Background drawn under the widgets, and the Theme's it is for.
    backdrop: Option<(Background, Box<dyn Backdrop>)>,
    /// A video Background's Frame Cache being built; the previous picture
    /// stays until it is ready.
    building: Option<(Background, Preparing)>,
    /// A Background that would not load, so it is not tried again.
    failed: Option<Background>,
}

impl Worker {
    fn new(env: CanvasEnv) -> Self {
        Self {
            fonts: FontBook::system(),
            clock: SystemClock::new(),
            sensors: None,
            refreshed: None,
            backdrop: None,
            building: None,
            failed: None,
            env,
        }
    }

    fn run(mut self, rx: &Receiver<Job>, on_frame: &impl Fn(Frame)) {
        let mut wanted: Option<Theme> = None;
        let mut redraw = false;
        loop {
            let moving = wanted.as_ref().is_some_and(|t| {
                t.widgets
                    .iter()
                    .any(|w| matches!(w.kind, WidgetKind::Data | WidgetKind::Progress(_)))
            });
            let wait = if redraw {
                Some(Duration::ZERO)
            } else if self.building.is_some() {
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
            redraw = false;
            match job {
                Ok(Job::Draw(theme)) => {
                    wanted = Some(*theme);
                    // A burst: only the newest is drawn.
                    while let Ok(job) = rx.try_recv() {
                        match job {
                            Job::Draw(theme) => wanted = Some(*theme),
                            Job::Picture(theme, reply) => {
                                let _ = reply.send(self.picture(&theme));
                            }
                        }
                    }
                }
                Ok(Job::Picture(theme, reply)) => {
                    let _ = reply.send(self.picture(&theme));
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let Some(theme) = &wanted else { continue };
            let (image, boxes) = self.draw(theme);
            on_frame(Frame {
                pixels: SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                ),
                boxes,
            });
            // The readings start after the first frame, then draw again
            // with them.
            if self.sensors.is_none() && theme_reads_sensors(theme) {
                self.sensors = Some(LiveSensors::start());
                redraw = true;
            }
        }
    }

    fn picture(&mut self, theme: &Theme) -> Result<Vec<u8>, String> {
        let (image, _) = self.draw(theme);
        encode_jpeg(&image, PICTURE_BYTES).map_err(|e| e.to_string())
    }

    /// The frame for `theme` and the box of each of its Items.
    fn draw(&mut self, theme: &Theme) -> (RgbImage, Vec<ItemBox>) {
        let size = self.env.device.canvas_size();
        self.load_background(theme, size);
        let renderer = Renderer::new(theme, size.0, &mut self.fonts);
        let time = self.clock.local_time();
        let sample = |worker: &mut Self| {
            let sensors: &mut dyn SensorSource = match &mut worker.sensors {
                Some(live) => {
                    if worker.refreshed.is_none_or(|at| at.elapsed() >= TICK) {
                        live.refresh();
                        worker.refreshed = Some(Instant::now());
                    }
                    live
                }
                None => &mut NoSensors,
            };
            renderer.samples(&time, sensors)
        };
        let samples = sample(self);
        let black;
        let background = match &mut self.backdrop {
            Some((_, backdrop)) => backdrop.frame(Duration::ZERO).0,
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
        if self.building.as_ref().is_some_and(|(bg, _)| bg != wanted) {
            self.building = None;
        }
        if self.building.is_none() {
            let done = Scene::prepare_off_thread(
                theme,
                &self.env.library,
                &self.env.device,
                self.env.video.clone(),
                || {},
            );
            self.building = Some((wanted.clone(), done));
        }
        let Some((_, done)) = &self.building else {
            return;
        };
        match done.result() {
            None => {}
            Some(Ok(())) => {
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
            Some(Err(_)) => {
                self.building = None;
                self.failed = Some(wanted.clone());
            }
        }
    }
}

fn theme_reads_sensors(theme: &Theme) -> bool {
    theme
        .widgets
        .iter()
        .any(|w| matches!(w.kind, WidgetKind::Data | WidgetKind::Progress(_)))
}
