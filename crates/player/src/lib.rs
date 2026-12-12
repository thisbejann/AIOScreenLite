//! Plays a Theme on the LCD: composes frames from the Theme's Background and
//! Sensor Widgets, and sends one only when something on it changed.
//!
//! The core seam is [`Player`]. It takes the LCD transport, the
//! [`SensorSource`], the [`Clock`] and a [`Backdrop`] as injected pieces, so
//! tests drive it with fakes ([`fake`]) and later tickets plug in real
//! sensors (#4, [`LiveSensors`]), a video Frame Cache as a Backdrop ([`VideoBackdrop`]) and Playback States
//! (#6) without reshaping it.

mod backdrop;
mod clock;
pub mod diag;
mod encode;
mod error;
pub mod fake;
mod fonts;
pub mod frame_cache;
mod player;
mod render;
mod sensors;
mod state;
mod tap;
mod timefmt;

pub use backdrop::{
    load_backdrop, load_scene, Backdrop, StaticBackdrop, VideoBackdrop, VideoOptions,
};
pub use clock::{Clock, LocalTime, SystemClock};
pub use diag::DiagHub;
pub use encode::{encode_jpeg, encode_jpeg_from};
pub use error::PlayerError;
pub use fonts::FontBook;
pub use frame_cache::{
    default_cache_root, find_ffmpeg, CacheRequest, FrameCache, FrameCacheStore, FrameCacheWriter,
    DEFAULT_FPS, DEFAULT_LIMIT_BYTES, MAX_FPS,
};
pub use player::{Player, REFRESH};
pub use render::{widget_text, Renderer};
pub use sensors::{
    tctl_celsius, CpuLoad, CpuTemperature, CpuTimes, GpuMetrics, GpuSample, GpuSensors,
    LiveSensors, Memory, MemoryStatus, NoSensors, Reader, Readings, SensorSource, SmnPort,
    SystemPort, THM_TCON_CUR_TMP,
};
pub use state::PlaybackState;
pub use tap::FrameTap;
