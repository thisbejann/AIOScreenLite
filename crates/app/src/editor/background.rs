//! The Background's side of the [`Session`]: selecting it, its fields, and
//! the still frame of a moving one.

use std::path::Path;

use aioscreen_player::media_size;
use aioscreen_theme::{Library, Placement};

use super::{media_of, Content, Edit, Inspector, Session, Still};

/// An imported Background: its path as a Theme stores it, and its pixels.
pub type Imported = Result<(String, (u32, u32)), String>;

/// Copies the picture or video at `source` into the library and reads its
/// size; what is not one leaves no copy behind.
pub fn import_background(library: &Library, source: &Path, ffmpeg: Option<&Path>) -> Imported {
    let relative = library.import_media(source).map_err(|e| e.to_string())?;
    let copy = library.media_path(&relative);
    match media_size(&copy, ffmpeg) {
        Ok(size) => Ok((relative, size)),
        Err(why) => {
            let _ = std::fs::remove_file(&copy);
            Err(why.to_string())
        }
    }
}

impl Session {
    /// The Background is selected, rather than an Item or nothing.
    pub fn background_selected(&self) -> bool {
        self.background && self.selected.is_empty()
    }

    /// The frame of a moving Background the canvas and the card picture show,
    /// counted from 0. A Background with fewer frames shows its last.
    pub fn still_frame(&self) -> usize {
        let theme = self.theme();
        if self.still.media == media_of(theme) {
            self.still.frame
        } else {
            // Back on the saved file after trying another: its saved frame.
            self.saved_still.on(theme)
        }
    }

    /// Chooses the still frame. True when it changed.
    pub fn set_still_frame(&mut self, frame: usize) -> bool {
        let changed = frame != self.still_frame();
        self.still = Still {
            media: media_of(self.theme()),
            frame,
        };
        changed
    }

    /// Sets the Background to `relative` (a media file in the library, of
    /// `media` pixels), covering the canvas, as one step to undo, and selects
    /// it. False when the document did not change.
    pub fn set_background(&mut self, relative: &str, media: (u32, u32)) -> bool {
        self.release();
        let theme = self.doc.theme();
        let placement = Placement::covering(media, (theme.width, theme.height));
        let before = self.doc.undo_depth();
        if self.doc.set_background(Some(relative), placement).is_err() {
            return false;
        }
        self.select(None);
        self.background = true;
        self.doc.undo_depth() > before
    }

    pub(super) fn background_inspector(&self) -> Inspector {
        let background = &self.doc.theme().background;
        let file = background.media.as_ref().map(|media| {
            let name = media.path.rsplit(['/', '\\']).next();
            name.unwrap_or(&media.path).to_owned()
        });
        let window = background.placement.held();
        Inspector {
            id: String::new(),
            x: window.x,
            y: window.y,
            scale: 1.0,
            content: Content::Background {
                file,
                zoom: window.zoom(),
            },
            style: None,
            mixed: Vec::new(),
        }
    }

    /// Writes one edit of the Background into the document.
    pub(super) fn apply_background(&mut self, edit: Edit) {
        let now = self.doc.theme().background.placement.held();
        let to = match edit {
            Edit::X(x) => Placement { x, ..now }.held(),
            Edit::Y(y) => Placement { y, ..now }.held(),
            Edit::Zoom(zoom) => now.zoomed(zoom),
            _ => return,
        };
        // A value the window is already at must not rewrite the file's own.
        if to != now {
            let _ = self.doc.set_placement(to);
        }
    }
}
