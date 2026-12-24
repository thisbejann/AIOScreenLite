//! The Theme Editor's logic, apart from its window: what is selected, how a
//! drag edits the document, what is saved and what is unsaved, and what to
//! do when the file changes under it. The window (`ui/editor.slint`) only
//! shows this and sends it clicks and keys.

use std::fmt;
use std::path::{Path, PathBuf};

use aioscreen_player::Bounds;
use aioscreen_theme::{content_hash, EditError, Saved, Theme, ThemeDocument, Widget, WidgetKind};
use serde_json::Value;

mod background;
mod inspector;
mod snap;
mod tools;

pub use background::{import_background, Imported};
pub use inspector::{source_label, time_formats, Content, Edit, Inspector, Mixed, Style};
pub use snap::Guide;
use tools::Drag;

/// An Item's box on the Theme's canvas, in the Theme's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemBox {
    pub id: String,
    pub label: String,
    pub bounds: Bounds,
    /// The player cannot draw this Item: the canvas shows a labelled box.
    pub placeholder: bool,
}

impl ItemBox {
    fn contains(&self, x: f64, y: f64) -> bool {
        let b = self.bounds;
        x >= b.left && x <= b.left + b.width && y >= b.top && y <= b.top + b.height
    }
}

/// An Item in the layer list.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub id: String,
    pub label: String,
    pub placeholder: bool,
}

/// `st02` for `1796861900002_st02`.
pub fn short_id(id: &str) -> &str {
    id.split_once('_').map_or(id, |(_, short)| short)
}

/// What the layer list and a Placeholder call an Item.
pub fn item_label(widget: &Widget) -> String {
    let short = short_id(&widget.id);
    let what = match widget.kind {
        WidgetKind::Data => widget.source.clone().unwrap_or_else(|| "reading".into()),
        WidgetKind::Text => format!("Text \"{}\"", widget.text),
        WidgetKind::Progress(_) => format!("Bar {}", widget.source.as_deref().unwrap_or("")),
        WidgetKind::Arc(_) => format!("Arc {}", widget.source.as_deref().unwrap_or("")),
        WidgetKind::Block(_) => "Block".into(),
        WidgetKind::Other => widget.item_type.clone(),
    };
    format!("{} ({short})", what.trim())
}

/// An Item the player cannot draw.
fn placeholder(widget: &Widget) -> bool {
    widget.kind == WidgetKind::Other
}

/// The Item on top at a point of the canvas.
pub fn item_at(boxes: &[ItemBox], x: f64, y: f64) -> Option<&ItemBox> {
    boxes.iter().rev().find(|b| b.contains(x, y))
}

/// A hit box for an Item whose text is empty or that has no size to speak of.
const MIN_BOX: f64 = 24.0;

/// A Placeholder's box when the Item gives no size.
const PLACEHOLDER_BOX: (f64, f64) = (160.0, 60.0);

/// The boxes of a Theme's Items in drawing order, from the renderer's
/// bounds for the Items it draws (`drawn`, in their own order) and the
/// Item's own size for the ones it does not.
pub fn item_boxes(theme: &Theme, drawn: &[Bounds]) -> Vec<ItemBox> {
    let mut drawn = drawn.iter();
    theme
        .widgets
        .iter()
        .filter_map(|w| {
            // A group has no box of its own (its members have), and cannot
            // be moved.
            if w.item_type == "group" {
                return None;
            }
            let placeholder = placeholder(w);
            let mut bounds = if placeholder {
                // Scaled about its centre, as what the player draws is.
                let (width, height) = w.size.unwrap_or(PLACEHOLDER_BOX);
                let (scaled_w, scaled_h) = (width * w.scale, height * w.scale_y);
                Bounds {
                    left: w.x + (width - scaled_w) / 2.0,
                    top: w.y + (height - scaled_h) / 2.0,
                    width: scaled_w,
                    height: scaled_h,
                }
            } else {
                *drawn.next()?
            };
            if w.id.is_empty() {
                return None;
            }
            bounds.width = bounds.width.max(MIN_BOX);
            bounds.height = bounds.height.max(MIN_BOX);
            Some(ItemBox {
                id: w.id.clone(),
                label: item_label(w),
                bounds,
                placeholder,
            })
        })
        .collect()
}

/// What the file on disk did, as the editor sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskChange {
    /// Nothing the editor has not already seen: our own save, or no change.
    None,
    /// An outside change, and nothing was unsaved: the editor took it.
    Reloaded,
    /// An outside change while edits are unsaved: the editor offers
    /// "Reload / Keep mine".
    Conflict,
}

/// Why a save did not happen.
#[derive(Debug)]
pub enum SaveError {
    /// The file holds a change the user has not answered: saving would
    /// destroy it.
    ChangedOnDisk,
    Edit(EditError),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedOnDisk => {
                f.write_str("the file changed on disk. Choose Reload or Keep mine first.")
            }
            Self::Edit(err) => err.fmt(f),
        }
    }
}

/// A still frame chosen for a moving Background. It belongs to that media
/// file: another one, after a swap or its undo, starts at its first frame.
#[derive(Clone)]
struct Still {
    media: Option<String>,
    frame: usize,
}

impl Still {
    /// The frame the file's card picture was saved with.
    fn of(doc: &ThemeDocument) -> Self {
        Self {
            media: media_of(doc.theme()),
            frame: doc.still_frame(),
        }
    }

    /// The frame to show of the Background `theme` has now.
    fn on(&self, theme: &Theme) -> usize {
        if self.media == media_of(theme) {
            self.frame
        } else {
            0
        }
    }
}

fn media_of(theme: &Theme) -> Option<String> {
    theme.background.media.as_ref().map(|m| m.path.clone())
}

/// A Theme open in the editor.
pub struct Session {
    doc: ThemeDocument,
    /// The document as last saved or loaded: unsaved means different.
    saved: Value,
    /// The fingerprint of the file as we last wrote or read it.
    disk: u64,
    /// The selected Items' ids.
    selected: Vec<String>,
    /// A click on empty canvas asked for the Background; it is selected
    /// while no Item is.
    background: bool,
    /// The still frame chosen on the slider, and the one the card picture
    /// was last saved with.
    still: Still,
    saved_still: Still,
    /// The last save could not draw the card picture.
    picture_stale: bool,
    drag: Option<Drag>,
    guides: Vec<Guide>,
    /// What Ctrl+C copied, and how often it has been pasted since.
    clipboard: Vec<Value>,
    pastes: u32,
    run: Option<inspector::Run>,
    conflict: bool,
}

impl Session {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, EditError> {
        let path = path.into();
        let doc = ThemeDocument::open(&path)?;
        let disk = fingerprint(&path).unwrap_or(0);
        let still = Still::of(&doc);
        Ok(Self {
            saved: doc.json().clone(),
            doc,
            disk,
            selected: Vec::new(),
            background: false,
            still: still.clone(),
            saved_still: still,
            picture_stale: false,
            drag: None,
            guides: Vec::new(),
            clipboard: Vec::new(),
            pastes: 0,
            run: None,
            conflict: false,
        })
    }

    pub fn theme(&self) -> &Theme {
        self.doc.theme()
    }

    pub fn path(&self) -> &Path {
        self.doc.path()
    }

    pub fn dirty(&self) -> bool {
        self.doc.json() != &self.saved
    }

    /// Closing would lose something: an edit, or another still frame for the
    /// card picture.
    pub fn unsaved(&self) -> bool {
        self.dirty() || self.still_frame() != self.saved_still.on(self.theme())
    }

    /// Save has something to write: what is [unsaved](Self::unsaved), or a
    /// picture the last save could not draw.
    pub fn can_save(&self) -> bool {
        self.unsaved() || self.picture_stale
    }

    pub fn can_undo(&self) -> bool {
        self.doc.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.doc.can_redo()
    }

    /// An outside change is waiting for the user's answer.
    pub fn conflict(&self) -> bool {
        self.conflict
    }

    /// The selected Item, when it is the only one.
    pub fn selected(&self) -> Option<&str> {
        match &self.selected[..] {
            [id] => Some(id),
            _ => None,
        }
    }

    /// Every selected Item's id.
    pub fn selection(&self) -> &[String] {
        &self.selected
    }

    /// Selects one Item alone, or nothing.
    pub fn select(&mut self, id: Option<String>) {
        self.run = None;
        self.background = false;
        self.selected = id
            .into_iter()
            .filter(|id| self.widget(id).is_some())
            .collect();
    }

    /// Adds an Item to the selection, or takes it out.
    pub fn toggle(&mut self, id: &str) {
        self.run = None;
        self.background = false;
        if let Some(at) = self.selected.iter().position(|s| s == id) {
            self.selected.remove(at);
        } else if self.widget(id).is_some() {
            self.selected.push(id.to_owned());
        }
    }

    /// Drops from the selection what the document no longer has.
    fn keep_existing(&mut self) {
        let mut selected = std::mem::take(&mut self.selected);
        selected.retain(|id| self.widget(id).is_some());
        self.selected = selected;
    }

    fn widget(&self, id: &str) -> Option<&Widget> {
        self.doc.theme().widgets.iter().find(|w| w.id == id)
    }

    /// The Items from the top of the Theme down, for the layer list.
    pub fn layers(&self) -> Vec<Layer> {
        self.doc
            .theme()
            .widgets
            .iter()
            .rev()
            .filter(|w| !w.id.is_empty())
            .map(|w| Layer {
                id: w.id.clone(),
                label: item_label(w),
                placeholder: placeholder(w),
            })
            .collect()
    }

    /// The name the file has: Delete asks about that one.
    pub fn saved_label(&self) -> &str {
        self.doc.saved_label()
    }

    /// Renames the Theme, to be written by the next save.
    pub fn rename(&mut self, label: &str) -> Result<(), EditError> {
        self.release();
        self.doc.rename(label)
    }

    pub fn undo(&mut self) -> bool {
        self.release();
        let changed = self.doc.undo();
        self.keep_existing();
        changed
    }

    pub fn redo(&mut self) -> bool {
        self.release();
        let changed = self.doc.redo();
        self.keep_existing();
        changed
    }

    /// Writes the document, and `preview_jpeg`, when there is one, as the picture of it the
    /// Theme picker shows. The first save of a Vendor App Theme makes an
    /// Edited Copy (ADR 0005); the session continues on the copy.
    pub fn save(
        &mut self,
        library_root: &Path,
        preview_jpeg: Option<&[u8]>,
    ) -> Result<Saved, SaveError> {
        self.release();
        // Looked at here, not left to the watcher: it takes a moment to
        // report, and may not be running.
        if fingerprint(self.doc.path()).is_some_and(|now| now != self.disk) {
            self.conflict = true;
            return Err(SaveError::ChangedOnDisk);
        }
        let frame = self.still_frame();
        let saved = match preview_jpeg {
            Some(jpeg) => self.doc.save_with_preview(library_root, jpeg, frame),
            None => self.doc.save(),
        }
        .map_err(SaveError::Edit)?;
        self.saved = self.doc.json().clone();
        if preview_jpeg.is_some() {
            self.still = Still {
                media: media_of(self.theme()),
                frame,
            };
            self.saved_still = self.still.clone();
        }
        self.picture_stale = preview_jpeg.is_none() && self.theme().background.media.is_some();
        self.disk = content_hash(self.doc.to_json_string().as_bytes());
        self.conflict = false;
        Ok(saved)
    }

    /// Reads the file again, dropping what was edited (Cancel and Reload).
    pub fn reload(&mut self) -> Result<(), EditError> {
        let doc = ThemeDocument::open(self.doc.path())?;
        self.disk = fingerprint(self.doc.path()).unwrap_or(self.disk);
        self.saved = doc.json().clone();
        self.doc = doc;
        self.drag = None;
        self.run = None;
        self.still = Still::of(&self.doc);
        self.saved_still = self.still.clone();
        self.conflict = false;
        self.keep_existing();
        Ok(())
    }

    /// "Keep mine": the file's current content is seen and ignored; the next
    /// save replaces it.
    pub fn keep_mine(&mut self) {
        self.commit();
        // Unsaved is now measured against their file, so undoing every edit
        // still leaves Save enabled.
        if let Ok(theirs) = ThemeDocument::open(self.doc.path()) {
            self.saved = theirs.json().clone();
        }
        self.disk = fingerprint(self.doc.path()).unwrap_or(self.disk);
        self.conflict = false;
    }

    /// Looks at the file after a change in the Themes folder. Our own saves
    /// match the fingerprint we took when we wrote them, so they are not
    /// outside changes.
    pub fn disk_changed(&mut self) -> DiskChange {
        let Some(now) = fingerprint(self.doc.path()) else {
            return DiskChange::None;
        };
        if now == self.disk {
            return DiskChange::None;
        }
        // A file that does not parse (half written, or deleted) is left
        // alone: the next change brings the real one.
        if ThemeDocument::open(self.doc.path()).is_err() {
            return DiskChange::None;
        }
        if self.unsaved() {
            self.conflict = true;
            DiskChange::Conflict
        } else {
            match self.reload() {
                Ok(()) => DiskChange::Reloaded,
                Err(_) => DiskChange::None,
            }
        }
    }
}

/// A fingerprint of the file's bytes, or `None` when it cannot be read.
fn fingerprint(path: &Path) -> Option<u64> {
    std::fs::read(path).ok().map(|bytes| content_hash(&bytes))
}
