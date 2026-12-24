//! AIOScreenLite's tray app: the player on a thread of its own, a tray icon,
//! and a settings window that exists only while it is open.
//!
//! The pieces tests reach are plain Rust: [`model`] (what the settings window
//! edits), [`vendor`] (finding the Vendor App), and [`engine`] (the player
//! thread). The window itself is `ui/settings.slint`.

pub mod canvas;
pub mod editor;
pub mod engine;
pub mod model;
pub mod programs;
pub mod recycle;
pub mod settings_view;
pub mod takeover;
pub mod vendor;

pub mod ui {
    slint::include_modules!();
}
