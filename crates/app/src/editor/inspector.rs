//! The inspector's side of the [`Session`]: what it shows for the selected
//! Item, the edits it makes, and adding Items. The window parses what the
//! user types into these; no UI strings reach the session.

use std::mem::{discriminant, Discriminant};

use aioscreen_player::default_time_format;
use aioscreen_theme::{
    Align, NewItem, Property, Rgba, SourceGroup, TextShadow, Widget, WidgetKind, SOURCES,
};

use super::Session;

/// What the inspector shows for the selected Item.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspector {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub content: Content,
    /// `None` for an Item that draws no text: a bar or a Placeholder.
    pub style: Option<Style>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Reading {
        source: String,
        /// Time sources only.
        format: Option<String>,
        /// Sensor sources only: decimals and whether the unit is hidden.
        number: Option<(u8, bool)>,
    },
    Text(String),
    /// A bar, which reads a sensor source.
    Bar {
        source: String,
    },
    /// A Placeholder: position and scale only.
    None,
    /// The Background: its x and y are those of its crop window, in percent
    /// of the picture.
    Background {
        /// The media's file name; `None` when the Theme has no Background.
        file: Option<String>,
        /// 1 to 4.
        zoom: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub font: String,
    pub size: f64,
    pub color: Rgba,
    pub bold: bool,
    pub align: Align,
    pub shadow: Option<TextShadow>,
}

/// One change from the inspector.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    X(f64),
    Y(f64),
    /// The Background's zoom, 1 to 4.
    Zoom(f64),
    Set(Property),
    Shadow(bool),
    ShadowX(f64),
    ShadowY(f64),
    ShadowColor(Rgba),
}

/// The shadow a text gets when it is turned on.
const NEW_SHADOW: TextShadow = TextShadow {
    offset_x: 2.0,
    offset_y: 2.0,
    color: Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 128,
    },
};

/// The field an edit changes: edits of one field in a row are one undo step.
type Field = (Discriminant<Edit>, Option<Discriminant<Property>>);

fn field(edit: &Edit) -> Field {
    let property = match edit {
        Edit::Set(property) => Some(discriminant(property)),
        _ => None,
    };
    (discriminant(edit), property)
}

/// The undo step still being typed or dragged.
pub(super) struct Run {
    id: String,
    field: Field,
    /// The undo depth before its first edit.
    mark: usize,
}

/// The name of a data source, as pickers show it.
pub fn source_label(source: &str) -> String {
    SOURCES
        .iter()
        .find(|(_, name, _)| *name == source)
        .map_or_else(
            || format!("(unknown: {source})"),
            |(_, _, label)| (*label).to_owned(),
        )
}

/// The formats offered for a time source (the Vendor App's lists), with
/// `current` kept in the list when the file holds another.
pub fn time_formats(source: &str, current: &str) -> Vec<String> {
    let offered: &[&str] = match source {
        "time_current_12h" => &[
            "YYYY/MM/DD h:mm:ss A",
            "YYYY/MM/DD h:mm A",
            "h:mm:ss A",
            "h:mm A",
            "YYYY/MM/DD",
            "YYYY/MM",
            "MM/DD",
        ],
        _ => &[
            "YYYY/MM/DD HH:mm:ss",
            "YYYY/MM/DD",
            "YYYY/MM",
            "MM/DD",
            "HH:mm:ss",
            "HH:mm",
            "mm:ss",
        ],
    };
    let mut formats: Vec<String> = offered.iter().map(|&f| f.to_owned()).collect();
    if !offered.contains(&current) {
        formats.insert(0, current.to_owned());
    }
    formats
}

fn content(widget: &Widget) -> Content {
    let source = widget.source.clone().unwrap_or_default();
    match widget.kind {
        WidgetKind::Data => {
            let group = SOURCES
                .iter()
                .find(|(_, name, _)| *name == source)
                .map(|(group, _, _)| *group);
            Content::Reading {
                format: default_time_format(&source)
                    .map(|default| widget.format.as_deref().unwrap_or(default).to_owned()),
                number: group
                    .filter(|&g| g != SourceGroup::Time)
                    .map(|_| (widget.decimals.min(3) as u8, widget.hide_unit)),
                source,
            }
        }
        WidgetKind::Text => Content::Text(widget.text.clone()),
        WidgetKind::Progress(_) => Content::Bar { source },
        WidgetKind::Other => Content::None,
    }
}

fn style(widget: &Widget) -> Option<Style> {
    matches!(widget.kind, WidgetKind::Data | WidgetKind::Text).then(|| Style {
        font: widget.font_families.first().cloned().unwrap_or_default(),
        size: widget.font_size,
        color: widget.color,
        bold: widget.bold,
        align: widget.align,
        shadow: widget.shadow,
    })
}

impl Session {
    /// `None` when nothing is selected, or a group, which has no fields.
    pub fn inspector(&self) -> Option<Inspector> {
        if self.background {
            return Some(self.background_inspector());
        }
        let widget = self.widget(self.selected.as_deref()?)?;
        (widget.item_type != "group").then(|| Inspector {
            id: widget.id.clone(),
            x: widget.x,
            y: widget.y,
            scale: widget.scale,
            content: content(widget),
            style: style(widget),
        })
    }

    /// Changes one field of the selected Item or Background. Edits of the same field of
    /// the same Item in a row are one undo step, until [`commit`](Self::commit)
    /// or another operation. True when the document changed.
    pub fn edit(&mut self, edit: Edit) -> bool {
        // The Background has no Item id: no Item's is empty.
        let id = match &self.selected {
            _ if self.background => String::new(),
            Some(id) => id.clone(),
            None => return false,
        };
        let field = field(&edit);
        let same = self
            .run
            .as_ref()
            .is_some_and(|run| run.id == id && run.field == field);
        if !same {
            self.release();
        }
        let before = self.doc.undo_depth();
        let mark = self.run.as_ref().map_or(before, |run| run.mark);
        self.apply(&id, edit);
        let changed = self.doc.undo_depth() > before;
        self.doc.merge_undo_since(mark);
        self.run = Some(Run { id, field, mark });
        changed
    }

    /// Writes one edit into the document. A refused value changes nothing.
    fn apply(&mut self, id: &str, edit: Edit) {
        if self.background {
            return self.apply_background(edit);
        }
        let Some(widget) = self.widget(id) else {
            return;
        };
        let (x, y, shadow) = (widget.x, widget.y, widget.shadow);
        let property = match edit {
            Edit::X(to) => {
                let _ = self.doc.move_item(id, to, y);
                return;
            }
            Edit::Y(to) => {
                let _ = self.doc.move_item(id, x, to);
                return;
            }
            // Only the Background zooms.
            Edit::Zoom(_) => return,
            Edit::Set(property) => property,
            Edit::Shadow(on) if on == shadow.is_some() => return,
            Edit::Shadow(on) => Property::Shadow(on.then_some(NEW_SHADOW)),
            Edit::ShadowX(offset_x) => {
                Property::Shadow(shadow.map(|s| TextShadow { offset_x, ..s }))
            }
            Edit::ShadowY(offset_y) => {
                Property::Shadow(shadow.map(|s| TextShadow { offset_y, ..s }))
            }
            Edit::ShadowColor(color) => Property::Shadow(shadow.map(|s| TextShadow { color, ..s })),
        };
        // Changing a part of a shadow that is not there adds none, and must
        // not remove what the file holds under that name.
        if property == Property::Shadow(None) && shadow.is_none() {
            return;
        }
        let _ = self.doc.set(id, &[property]);
    }

    /// Ends the undo step being typed or dragged in the inspector. A drag on
    /// the canvas goes on: a field reports losing focus only after the press
    /// that took it, which may have begun one.
    pub fn commit(&mut self) {
        self.run = None;
    }

    /// Adds an Item on top, about the middle of the canvas, and selects it.
    pub fn add(&mut self, item: NewItem) -> bool {
        self.release();
        // The session has no fonts: the Vendor default is 24 px Arial, which
        // is about half its size wide per character.
        let characters = match &item {
            NewItem::Reading(_) => 4,
            NewItem::Text(text) => text.chars().count(),
        };
        let theme = self.doc.theme();
        let x = (f64::from(theme.width) / 2.0 - characters as f64 * 6.0).round();
        let y = (f64::from(theme.height) / 2.0 - 14.0).round();
        let Ok(id) = self.doc.add(item, x, y) else {
            return false;
        };
        self.select(Some(id));
        true
    }
}
