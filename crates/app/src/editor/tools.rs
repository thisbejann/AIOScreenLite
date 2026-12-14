//! The canvas tools of a [`Session`]: the pointer's drags (moving the
//! selection, scaling an Item, boxing Items in), and the edits of the whole
//! selection. Each drag or command undoes as one step.

use aioscreen_player::Bounds;
use aioscreen_theme::{EditError, Toward};

use super::snap::{snap, Guide};
use super::{item_at, ItemBox, Session};

/// How far a pasted copy lands from what was copied, per paste.
const PASTE_STEP: f64 = 20.0;

/// The scales a handle may give an Item.
const SCALE_RANGE: (f64, f64) = (0.05, 100.0);

/// What the pointer is doing while its button is down.
pub(super) enum Drag {
    Move {
        /// The dragged Items and where each was.
        items: Vec<(String, (f64, f64))>,
        grab: (f64, f64),
        /// Around the dragged Items' boxes when the drag began.
        around: Option<Bounds>,
        /// The other Items' boxes, to snap to.
        others: Vec<Bounds>,
        /// The pressed Item, to be selected alone if it never moves.
        click: Option<String>,
        moved: bool,
        /// The undo depth before the drag, so it undoes as one step.
        mark: usize,
    },
    Scale {
        id: String,
        /// The Item's box centre, which scaling keeps.
        centre: (f64, f64),
        /// How far from the centre the pointer took the handle.
        grabbed: f64,
        start: (f64, f64),
        mark: usize,
    },
    Marquee {
        from: (f64, f64),
        /// What Ctrl keeps selected.
        kept: Vec<String>,
        boxes: Vec<ItemBox>,
        /// The box dragged out so far.
        area: Bounds,
        ctrl: bool,
    },
}

fn union(boxes: impl Iterator<Item = Bounds>) -> Option<Bounds> {
    boxes.reduce(|a, b| {
        let left = a.left.min(b.left);
        let top = a.top.min(b.top);
        Bounds {
            left,
            top,
            width: (a.left + a.width).max(b.left + b.width) - left,
            height: (a.top + a.height).max(b.top + b.height) - top,
        }
    })
}

fn overlaps(a: Bounds, b: Bounds) -> bool {
    a.left <= b.left + b.width
        && b.left <= a.left + a.width
        && a.top <= b.top + b.height
        && b.top <= a.top + a.height
}

fn corners(b: Bounds) -> [(f64, f64); 4] {
    [
        (b.left, b.top),
        (b.left + b.width, b.top),
        (b.left, b.top + b.height),
        (b.left + b.width, b.top + b.height),
    ]
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl Session {
    /// The pointer went down at `at`. On the handle of the one selected Item
    /// (within `handle` of a corner) it starts scaling; on an Item it selects
    /// it, or with `ctrl` adds or removes it, and starts moving the
    /// selection; elsewhere it starts a box that selects what it touches.
    pub fn press(&mut self, boxes: &[ItemBox], at: (f64, f64), ctrl: bool, handle: f64) {
        self.release();
        self.background = false;
        if let Some(drag) = self.handle_at(boxes, at, handle) {
            self.drag = Some(drag);
            return;
        }
        let Some(hit) = item_at(boxes, at.0, at.1).map(|b| b.id.clone()) else {
            if !ctrl {
                self.select(None);
            }
            self.drag = Some(Drag::Marquee {
                from: at,
                kept: self.selected.clone(),
                boxes: boxes.to_vec(),
                area: Bounds {
                    left: at.0,
                    top: at.1,
                    width: 0.0,
                    height: 0.0,
                },
                ctrl,
            });
            return;
        };
        let was_selected = self.selected.contains(&hit);
        if ctrl {
            self.toggle(&hit);
            if was_selected {
                return;
            }
        } else if !was_selected {
            self.select(Some(hit.clone()));
        }
        let items = self.positions();
        let dragged = |b: &&ItemBox| items.iter().any(|(id, _)| *id == b.id);
        self.drag = Some(Drag::Move {
            around: union(boxes.iter().filter(dragged).map(|b| b.bounds)),
            others: boxes
                .iter()
                .filter(|b| !dragged(b))
                .map(|b| b.bounds)
                .collect(),
            click: (was_selected && !ctrl).then_some(hit),
            grab: at,
            moved: false,
            mark: self.doc.undo_depth(),
            items,
        });
    }

    /// Scaling, when `at` is on a corner of the one selected Item.
    fn handle_at(&self, boxes: &[ItemBox], at: (f64, f64), handle: f64) -> Option<Drag> {
        let id = self.selected()?;
        let item = boxes.iter().find(|b| b.id == id)?;
        let bounds = item.bounds;
        // Inside the box a handle takes no more than a quarter of it, so a
        // small Item can still be dragged; outside it, another Item under the
        // pointer narrows the handle to what is drawn.
        let inside = item_at(std::slice::from_ref(item), at.0, at.1).is_some();
        let near = if inside {
            handle.min(bounds.width / 4.0).min(bounds.height / 4.0)
        } else if item_at(boxes, at.0, at.1).is_some() {
            handle * 0.6
        } else {
            handle
        };
        corners(bounds)
            .into_iter()
            .find(|&(x, y)| (x - at.0).abs() <= near && (y - at.1).abs() <= near)?;
        let centre = (
            bounds.left + bounds.width / 2.0,
            bounds.top + bounds.height / 2.0,
        );
        let widget = self.widget(id)?;
        Some(Drag::Scale {
            id: id.to_owned(),
            centre,
            grabbed: distance(at, centre).max(1.0),
            start: (widget.scale, widget.scale_y),
            mark: self.doc.undo_depth(),
        })
    }

    /// The pointer moved to `(x, y)` with the button down. A moved selection
    /// snaps within `snap_reach` (0 turns that off). True when the document
    /// changed.
    pub fn drag_to(&mut self, x: f64, y: f64, snap_reach: f64) -> bool {
        self.guides.clear();
        let canvas = self.doc.theme();
        let canvas = (f64::from(canvas.width), f64::from(canvas.height));
        let depth = self.doc.undo_depth();
        match &mut self.drag {
            None => return false,
            Some(Drag::Marquee {
                from,
                kept,
                boxes,
                area,
                ..
            }) => {
                *area = Bounds {
                    left: from.0.min(x),
                    top: from.1.min(y),
                    width: (x - from.0).abs(),
                    height: (y - from.1).abs(),
                };
                let mut selected = kept.clone();
                for b in boxes.iter().filter(|b| overlaps(b.bounds, *area)) {
                    if !selected.contains(&b.id) {
                        selected.push(b.id.clone());
                    }
                }
                self.selected = selected;
                return false;
            }
            Some(Drag::Move {
                items,
                grab,
                around,
                others,
                moved,
                ..
            }) => {
                *moved = true;
                let mut shift = (x - grab.0, y - grab.1);
                if let (Some(around), true) = (around, snap_reach > 0.0) {
                    let moving = Bounds {
                        left: around.left + shift.0,
                        top: around.top + shift.1,
                        ..*around
                    };
                    let (by, guides) = snap(moving, others, canvas, snap_reach);
                    shift = (shift.0 + by.0, shift.1 + by.1);
                    self.guides = guides;
                }
                for (id, origin) in items {
                    // An Item with no position of its own stays.
                    let _ = self.doc.move_item(
                        id,
                        (origin.0 + shift.0).round(),
                        (origin.1 + shift.1).round(),
                    );
                }
            }
            Some(Drag::Scale {
                id,
                centre,
                grabbed,
                start,
                ..
            }) => {
                let smallest = SCALE_RANGE.0 / start.0.min(start.1);
                let largest = SCALE_RANGE.1 / start.0.max(start.1);
                let factor = (distance((x, y), *centre) / *grabbed)
                    .max(smallest)
                    .min(largest);
                let round = |n: f64| (n * 1000.0).round() / 1000.0;
                let _ = self
                    .doc
                    .set_scale(id, round(start.0 * factor), round(start.1 * factor));
            }
        }
        self.doc.undo_depth() != depth
    }

    /// The pointer went up: the drag so far is one step to undo.
    pub fn release(&mut self) {
        self.run = None;
        self.guides.clear();
        match self.drag.take() {
            Some(Drag::Move {
                click, moved, mark, ..
            }) => {
                self.doc.merge_undo_since(mark);
                if let (Some(id), false) = (click, moved) {
                    self.select(Some(id));
                }
            }
            Some(Drag::Scale { mark, .. }) => self.doc.merge_undo_since(mark),
            // A click on empty canvas, not a box dragged over it.
            Some(Drag::Marquee { area, ctrl, .. }) => {
                self.background = !ctrl && area.width == 0.0 && area.height == 0.0;
            }
            None => {}
        }
    }

    /// The lines the dragged selection is snapped to.
    pub fn guides(&self) -> &[Guide] {
        &self.guides
    }

    /// The box being dragged out to select Items.
    pub fn marquee(&self) -> Option<Bounds> {
        match &self.drag {
            Some(Drag::Marquee { area, .. }) => Some(*area),
            _ => None,
        }
    }

    /// The selected Items that have a position of their own, and where.
    fn positions(&self) -> Vec<(String, (f64, f64))> {
        self.selected
            .iter()
            .filter_map(|id| self.widget(id))
            .filter(|w| w.item_type != "group")
            .map(|w| (w.id.clone(), (w.x, w.y)))
            .collect()
    }

    /// The selection from the back of the Theme to the front.
    fn selection_in_order(&self) -> Vec<String> {
        self.doc
            .theme()
            .widgets
            .iter()
            .filter(|w| self.selected.contains(&w.id))
            .map(|w| w.id.clone())
            .collect()
    }

    /// Runs several edits as one undo step. True when the document changed.
    fn as_one_step(&mut self, edits: impl FnOnce(&mut Self)) -> bool {
        self.release();
        let mark = self.doc.undo_depth();
        edits(self);
        self.doc.merge_undo_since(mark);
        self.doc.undo_depth() > mark
    }

    /// Moves the selection by whole pixels. True when it moved.
    pub fn nudge(&mut self, dx: i32, dy: i32) -> bool {
        self.as_one_step(|s| {
            for (id, (x, y)) in s.positions() {
                let _ = s.doc.move_item(&id, x + f64::from(dx), y + f64::from(dy));
            }
        })
    }

    /// Removes the selection. A group goes once its Items have; one with
    /// Items left in it stays, and says so.
    pub fn delete(&mut self) -> Result<bool, EditError> {
        let mut ids = self.selection_in_order();
        ids.sort_by_key(|id| self.widget(id).is_some_and(|w| w.item_type == "group"));
        let mut refused = None;
        let changed = self.as_one_step(|s| {
            for id in &ids {
                if let Err(why) = s.doc.remove(id) {
                    refused = Some(why);
                }
            }
        });
        self.keep_existing();
        refused.map_or(Ok(changed), Err)
    }

    /// Copies each selected Item just above itself and selects the copies.
    pub fn duplicate(&mut self) -> Result<bool, EditError> {
        let ids = self.selection_in_order();
        let mut copies = Vec::new();
        let mut refused = None;
        let changed = self.as_one_step(|s| {
            for id in &ids {
                match s.doc.duplicate(id) {
                    Ok(copy) => copies.push(copy),
                    Err(why) => refused = Some(why),
                }
            }
        });
        if !copies.is_empty() {
            self.selected = copies;
        }
        refused.map_or(Ok(changed), Err)
    }

    /// Puts the selected Items (groups aside) on the clipboard. Returns how
    /// many; with none, the clipboard keeps what it had.
    pub fn copy(&mut self) -> usize {
        let entries: Vec<_> = self
            .selection_in_order()
            .iter()
            .filter(|id| self.widget(id).is_some_and(|w| w.item_type != "group"))
            .filter_map(|id| self.doc.item_json(id).ok())
            .collect();
        let copied = entries.len();
        if copied > 0 {
            self.clipboard = entries;
            self.pastes = 0;
        }
        copied
    }

    /// Adds what was copied on top and selects it.
    pub fn paste(&mut self) -> Result<bool, EditError> {
        self.release();
        if self.clipboard.is_empty() {
            return Ok(false);
        }
        let offset = PASTE_STEP * f64::from(self.pastes + 1);
        let ids = self.doc.insert_copies(&self.clipboard, offset)?;
        self.pastes += 1;
        self.selected = ids;
        Ok(true)
    }

    /// Moves each selected Item one step in the draw order, keeping the
    /// selection's own order. Those already at that end stay.
    pub fn reorder(&mut self, toward: Toward) -> bool {
        let mut ids = self.selection_in_order();
        if toward == Toward::Front {
            ids.reverse();
        }
        self.as_one_step(|s| {
            for id in &ids {
                let order = &s.doc.theme().widgets;
                let neighbour =
                    order
                        .iter()
                        .position(|w| w.id == *id)
                        .and_then(|at| match toward {
                            Toward::Front => order.get(at + 1),
                            Toward::Back => at.checked_sub(1).and_then(|i| order.get(i)),
                        });
                // Passing a selected neighbour would undo its own step.
                if neighbour.is_some_and(|n| !s.selected.contains(&n.id)) {
                    let _ = s.doc.reorder(id, toward);
                }
            }
        })
    }

    /// Drops an Item on a row of the layer list (0 is the top): it takes that
    /// row, and the rows between move one.
    pub fn move_layer(&mut self, id: &str, row: usize) -> bool {
        let layers = self.layers();
        let Some(target) = layers.get(row.min(layers.len().saturating_sub(1))) else {
            return false;
        };
        let target = target.id.clone();
        self.as_one_step(|s| {
            let _ = s.doc.move_in_order(id, &target);
        })
    }
}
