//! The Background's side of the [`Session`]: selecting it, its fields, and
//! the still frame of a moving one.

use aioscreen_theme::Placement;

use super::{Content, Edit, Inspector, Session};

impl Session {
    /// The Background is selected, rather than an Item or nothing.
    pub fn background_selected(&self) -> bool {
        self.background
    }

    /// The frame of a moving Background the canvas and the card picture show,
    /// counted from 0. A Background with fewer frames shows its last.
    pub fn still_frame(&self) -> usize {
        self.frame
    }

    /// Chooses the still frame. True when it changed.
    pub fn set_still_frame(&mut self, frame: usize) -> bool {
        let changed = frame != self.frame;
        self.frame = frame;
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
        self.frame = 0;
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
