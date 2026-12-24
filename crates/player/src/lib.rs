//! Plays a Theme on the LCD: composes frames from the Theme's Background and
//! Sensor Widgets, and sends one only when something on it changed.
//!
//! The core seam is [`Player`]. It takes the LCD transport, the
//! [`SensorSource`], the [`Clock`] and a [`Backdrop`] as injected pieces, so
//! tests drive it with fakes ([`fake`]) and later tickets plug in real
//! sensors (#4, [`LiveSensors`]), a video Frame Cache as a Backdrop ([`VideoBackdrop`]), and Playback States
//! with [`Signals`] and [`Settings`] (#6): the policy is a pure function,
//! the player applies it.

mod backdrop;
mod clock;
pub mod diag;
mod encode;
mod error;
pub mod fake;
mod fonts;
pub mod frame_cache;
pub mod import;
mod panel;
mod player;
mod policy;
mod render;
mod report;
mod rotation;
mod scene;
mod sensors;
mod settings;
mod shapes;
mod signals;
mod state;
pub mod sysdirs;
mod tap;
mod theme_watch;
mod timefmt;
#[cfg(windows)]
mod winsignals;

pub use backdrop::{
    load_backdrop, load_scene, media_size, Backdrop, StaticBackdrop, VideoBackdrop, VideoOptions,
};
pub use clock::{Clock, LocalTime, SystemClock};
pub use diag::DiagHub;
pub use encode::{encode_jpeg, FrameEncoder};
pub use error::PlayerError;
pub use fonts::FontBook;
pub use frame_cache::{
    default_cache_root, find_ffmpeg, BuildProgress, CacheHold, CacheRequest, FrameCache,
    FrameCacheStore, FrameCacheWriter, DEFAULT_FPS, DEFAULT_LIMIT_BYTES, MAX_FPS,
};
pub use panel::{mask_unseen, panel_marks, to_panel, PanelMarks};
pub use player::number::{number_picture, still_frame, NUMBER_FOR};
pub use player::preview::{PreviewHost, PreviewPhase, PreviewStatus, PREVIEW_EVERY};
pub use player::{Loader, Player, Reconnect, REFRESH};
pub use policy::{decide, decide_preview, program_key, Debounce, Decision, PcState};
pub use render::{default_time_format, sample, widget_text, Bounds, Renderer, Sample};
pub use report::{Limit, PlayReport};
pub use rotation::Rotation;
pub use scene::{Preparing, Scene};
pub use sensors::{
    tctl_celsius, CpuLoad, CpuPower, CpuTemperature, CpuTimes, GpuMetrics, GpuSample, GpuSensors,
    LiveSensors, Memory, MemoryStatus, MsrPort, NoSensors, Reader, Readings, SensorHub,
    SensorSource, SharedReadings, SmnPort, SystemPort, MSR_PKG_ENERGY_STAT, MSR_PWR_UNIT,
    THM_TCON_CUR_TMP,
};
pub use settings::{
    AppRule, LcdSettings, Reload, RuleWhen, Settings, SettingsFile, TriggerAction, Triggers,
    DEFAULT_BRIGHTNESS, DEFAULT_CACHE_LIMIT_MB, DEFAULT_DEBOUNCE_MS,
};
pub use signals::{AudioGate, Needs, NoSignals, Signals};
pub use state::PlaybackState;
pub use tap::FrameTap;
pub use theme_watch::ThemeWatch;
#[cfg(windows)]
pub use winsignals::{window_title, Waker, WatchedSignals, WINDOW_CLASS, WM_SIMULATE_DISPLAY};
