//! The inspector column's side of the window: the session's
//! [`Inspector`](aioscreenlite::editor::Inspector) put into the column, and
//! what the user types and picks turned into edits.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use aioscreen_player::FontBook;
use aioscreen_theme::{Align, NewItem, Property, Rgba, SourceGroup, SOURCES};
use aioscreenlite::editor::{source_label, time_formats, Content, Edit, Inspector, Mixed};
use aioscreenlite::ui::{
    EditorWindow, FontRow, InspectorField, InspectorFields, InspectorKind, InspectorPicker,
    InspectorState, InspectorToggle, SourceRow,
};
use slint::{
    Color, ComponentHandle, Image, Model, ModelNotify, ModelRc, ModelTracker, Rgba8Pixel,
    SharedPixelBuffer,
};

use super::{sync, with_app, App};

/// The height of the font picker's samples, before the screen's scale.
const SAMPLE_SIZE: f32 = 22.0;

/// The installed families for the font picker, each drawn in its own face
/// when its row is first shown. Lives with the editor window.
pub(super) struct FontList {
    fonts: RefCell<FontBook>,
    names: Vec<String>,
    /// The names that match the search, as indices into `names`.
    shown: RefCell<Vec<usize>>,
    current: RefCell<String>,
    samples: RefCell<HashMap<usize, Image>>,
    /// The samples' height in screen pixels.
    size: f32,
    notify: ModelNotify,
}

impl FontList {
    fn new(scale: f32) -> Self {
        let mut fonts = FontBook::system();
        let names = fonts.families().to_vec();
        Self {
            fonts: RefCell::new(fonts),
            shown: RefCell::new((0..names.len()).collect()),
            names,
            current: RefCell::default(),
            samples: RefCell::default(),
            size: SAMPLE_SIZE * scale,
            notify: ModelNotify::default(),
        }
    }

    fn search(&self, text: &str) {
        let wanted = text.trim().to_lowercase();
        *self.shown.borrow_mut() = (0..self.names.len())
            .filter(|&i| self.names[i].to_lowercase().contains(&wanted))
            .collect();
        self.notify.reset();
    }

    fn mark(&self, family: &str) {
        if *self.current.borrow() != family {
            *self.current.borrow_mut() = family.to_owned();
            self.notify.reset();
        }
    }

    fn sample(&self, index: usize) -> Image {
        self.samples
            .borrow_mut()
            .entry(index)
            .or_insert_with(|| {
                let name = &self.names[index];
                let drawn = self.fonts.borrow_mut().sample(name, name, self.size);
                let Some(coverage) = drawn else {
                    return Image::default();
                };
                let mut pixels =
                    SharedPixelBuffer::<Rgba8Pixel>::new(coverage.width(), coverage.height());
                for (pixel, covered) in pixels.make_mut_slice().iter_mut().zip(coverage.pixels()) {
                    *pixel = Rgba8Pixel::new(255, 255, 255, covered.0[0]);
                }
                Image::from_rgba8(pixels)
            })
            .clone()
    }
}

impl Model for FontList {
    type Data = FontRow;

    fn row_count(&self) -> usize {
        self.shown.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<FontRow> {
        let index = *self.shown.borrow().get(row)?;
        let name = &self.names[index];
        Some(FontRow {
            name: name.into(),
            current: name.eq_ignore_ascii_case(&self.current.borrow()),
            sample: self.sample(index),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// The column's state the window does not keep itself.
#[derive(Default)]
pub(super) struct Column {
    fonts: Option<Rc<FontList>>,
    /// The colour the picker's sliders were last set from, or gave.
    colour: Cell<Option<Rgba>>,
}

impl Column {
    /// Puts the selected Item into the column.
    pub(super) fn sync(&self, ui: &EditorWindow, inspector: Option<Inspector>) {
        let state = ui.global::<InspectorState>();
        let fields = inspector.as_ref().map(fields).unwrap_or_default();
        // Another Item: its fields, not the last one's picker.
        if fields.id != state.get_fields().id {
            state.set_picker(InspectorPicker::None);
        }
        state.set_fields(fields);
        let Some(inspector) = inspector else {
            return;
        };
        match &inspector.content {
            Content::Reading { source, format, .. } => {
                let current = if inspector.mixed.contains(&Mixed::Source) {
                    ""
                } else {
                    source
                };
                sync(state.get_sources(), source_rows(current, true), |m| {
                    state.set_sources(m)
                });
                let formats = format
                    .as_deref()
                    .map(|format| time_formats(source, format))
                    .unwrap_or_default();
                let formats = formats.into_iter().map(Into::into).collect();
                sync(state.get_formats(), formats, |m| state.set_formats(m));
            }
            Content::Bar { source } => {
                let current = if inspector.mixed.contains(&Mixed::Source) {
                    ""
                } else {
                    source
                };
                sync(state.get_sources(), source_rows(current, false), |m| {
                    state.set_sources(m)
                });
            }
            Content::Text(_) | Content::None | Content::Background { .. } => {}
        }
        let Some(style) = &inspector.style else {
            return;
        };
        if let Some(fonts) = &self.fonts {
            let shared = !inspector.mixed.contains(&Mixed::Font);
            fonts.mark(if shared { &style.font } else { "" });
        }
        // The shadow was undone: nothing is left for its picker to change.
        if state.get_picker() == InspectorPicker::ShadowColour && style.shadow.is_none() {
            state.set_picker(InspectorPicker::None);
        }
        let colour = match state.get_picker() {
            InspectorPicker::ShadowColour => style.shadow.map_or(style.color, |s| s.color),
            _ => style.color,
        };
        state.set_colour(slint_colour(colour));
        let differs = if state.get_picker() == InspectorPicker::ShadowColour {
            Mixed::ShadowColor
        } else {
            Mixed::Color
        };
        let shown = if inspector.mixed.contains(&differs) {
            String::new()
        } else {
            hex(colour)
        };
        state.set_hex(shown.into());
        // Only when the colour came from elsewhere: a grey keeps the hue the
        // user is on.
        if self.colour.get() != Some(colour) {
            let (h, s, v) = to_hsv(colour);
            state.set_hue(h);
            state.set_saturation(s);
            state.set_value(v);
            state.set_opacity(f32::from(colour.a) / 255.0);
            self.colour.set(Some(colour));
        }
        state.set_hue_colour(slint_colour(from_hsv(state.get_hue(), 1.0, 1.0, 1.0)));
    }
}

fn number(n: f64) -> String {
    let text = format!("{n:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn fields(i: &Inspector) -> InspectorFields {
    let mut f = InspectorFields {
        shown: true,
        id: i.id.as_str().into(),
        x: number(i.x).into(),
        y: number(i.y).into(),
        scale: number(i.scale).into(),
        kind: InspectorKind::Placeholder,
        ..Default::default()
    };
    match &i.content {
        Content::Reading {
            source,
            format,
            number,
        } => {
            f.kind = InspectorKind::Reading;
            f.source_label = source_label(source).into();
            f.has_format = format.is_some();
            f.format = format.as_deref().unwrap_or_default().into();
            f.has_number = number.is_some();
            let (decimals, hide_unit) = number.unwrap_or_default();
            f.decimals = decimals.into();
            f.hide_unit = hide_unit;
        }
        Content::Text(text) => {
            f.kind = InspectorKind::Text;
            f.text = text.as_str().into();
        }
        Content::Bar { source } => {
            f.kind = InspectorKind::Bar;
            f.source_label = source_label(source).into();
        }
        Content::None => {}
        Content::Background { file, zoom } => {
            f.kind = InspectorKind::Background;
            f.file = file.as_deref().unwrap_or_default().into();
            f.zoom = number(zoom * 100.0).into();
        }
    }
    if let Some(style) = &i.style {
        f.has_style = true;
        f.font = style.font.as_str().into();
        f.size = number(style.size).into();
        f.color = slint_colour(style.color);
        f.bold = style.bold;
        f.align = match style.align {
            Align::Left => 0,
            Align::Center => 1,
            Align::Right => 2,
        };
        if let Some(shadow) = style.shadow {
            f.shadow = true;
            f.shadow_x = number(shadow.offset_x).into();
            f.shadow_y = number(shadow.offset_y).into();
            f.shadow_color = slint_colour(shadow.color);
        }
    }
    for field in &i.mixed {
        blank(&mut f, *field);
    }
    f
}

/// Empties what the selected Items do not agree on.
fn blank(f: &mut InspectorFields, field: Mixed) {
    match field {
        Mixed::X => f.x = Default::default(),
        Mixed::Y => f.y = Default::default(),
        Mixed::Scale => f.scale = Default::default(),
        Mixed::Source => f.source_label = Default::default(),
        Mixed::Text => f.text = Default::default(),
        Mixed::Format => f.format = Default::default(),
        Mixed::Decimals => f.decimals = -1,
        // Already off.
        Mixed::HideUnit | Mixed::Bold => {}
        Mixed::Font => f.font = Default::default(),
        Mixed::Size => f.size = Default::default(),
        Mixed::Color => f.color = Color::default(),
        Mixed::Align => f.align = -1,
        Mixed::ShadowX => f.shadow_x = Default::default(),
        Mixed::ShadowY => f.shadow_y = Default::default(),
        Mixed::ShadowColor => f.shadow_color = Color::default(),
    }
}

/// The source picker's rows. A bar reads a number, so no clocks for it.
fn source_rows(current: &str, clocks: bool) -> Vec<SourceRow> {
    let mut rows = Vec::new();
    let mut last = None;
    for &(group, source, label) in SOURCES {
        if group == SourceGroup::Time && !clocks {
            continue;
        }
        if last != Some(group) {
            last = Some(group);
            let header = match group {
                SourceGroup::Cpu => "CPU",
                SourceGroup::Gpu => "GPU",
                SourceGroup::Ram => "RAM",
                SourceGroup::Time => "Time",
            };
            rows.push(SourceRow {
                header: true,
                label: header.into(),
                ..Default::default()
            });
        }
        rows.push(SourceRow {
            header: false,
            label: label.into(),
            source: source.into(),
            current: source == current,
        });
    }
    rows
}

fn slint_colour(c: Rgba) -> Color {
    Color::from_argb_u8(c.a, c.r, c.g, c.b)
}

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// `#rrggbb`, the `#` optional, at the opacity `a`.
fn parse_hex(text: &str, a: u8) -> Option<Rgba> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(Rgba { r, g, b, a })
}

/// Hue, saturation and value, each 0 to 1.
fn to_hsv(c: Rgba) -> (f32, f32, f32) {
    let [r, g, b] = [c.r, c.g, c.b].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let span = max - r.min(g).min(b);
    let sixths = if span == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / span).rem_euclid(6.0)
    } else if max == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    let saturation = if max == 0.0 { 0.0 } else { span / max };
    (sixths / 6.0, saturation, max)
}

fn from_hsv(h: f32, s: f32, v: f32, a: f32) -> Rgba {
    let channel = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        let share = v - v * s * k.min(4.0 - k).clamp(0.0, 1.0);
        (share * 255.0).round() as u8
    };
    Rgba {
        r: channel(5.0),
        g: channel(3.0),
        b: channel(1.0),
        a: (a * 255.0).round() as u8,
    }
}

/// The edit a typed field asks for, or `None` while it is not yet a value.
fn typed(field: InspectorField, text: &str, opacity: u8, shadow: bool) -> Option<Edit> {
    let number = || text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    Some(match field {
        InspectorField::X => Edit::X(number()?),
        InspectorField::Y => Edit::Y(number()?),
        InspectorField::Scale => Edit::Set(Property::Scale(number()?)),
        // Under 100 % is a number still being typed, and applying it would
        // lose where the window was.
        InspectorField::Zoom => Edit::Zoom(Some(number()?).filter(|&n| n >= 100.0)? / 100.0),
        InspectorField::Size => Edit::Set(Property::Size(number()?)),
        InspectorField::ShadowX => Edit::ShadowX(number()?),
        InspectorField::ShadowY => Edit::ShadowY(number()?),
        InspectorField::Text => Edit::Set(Property::Text(text.to_owned())),
        InspectorField::Hex => coloured(parse_hex(text, opacity)?, shadow),
    })
}

fn coloured(colour: Rgba, shadow: bool) -> Edit {
    if shadow {
        Edit::ShadowColor(colour)
    } else {
        Edit::Set(Property::Color(colour))
    }
}

/// What the colour picker is changing, the shadow's colour or the text's, and
/// its opacity now.
fn target(app: &App) -> Option<(bool, u8)> {
    let editor = app.editor.as_ref()?;
    let style = editor.session.inspector()?.style?;
    let shadow = editor.ui.global::<InspectorState>().get_picker() == InspectorPicker::ShadowColour;
    let colour = if shadow {
        style.shadow?.color
    } else {
        style.color
    };
    Some((shadow, colour.a))
}

fn edit(edit: Edit) {
    with_app(|app| app.editor_edit(|s, _| s.edit(edit)));
}

/// An edit that is a whole step on its own: a click, not typing or a drag.
fn pick(edit: Edit) {
    with_app(|app| {
        app.editor_edit(|s, _| {
            s.commit();
            let changed = s.edit(edit);
            s.commit();
            changed
        })
    });
}

fn current() -> Option<Inspector> {
    with_app(|app| app.editor.as_ref()?.session.inspector()).flatten()
}

fn add(item: NewItem) {
    with_app(|app| app.editor_edit(|s, _| s.add(item)));
}

pub(super) fn wire(ui: &EditorWindow) {
    // CPU load reads on every PC; a temperature may show "--".
    ui.on_add_reading(|| add(NewItem::Reading("cpuLayout_utilization".into())));
    ui.on_add_text(|| add(NewItem::Text("Text".into())));

    let state = ui.global::<InspectorState>();
    state.on_field(|field, text| {
        let (shadow, opacity) = with_app(|app| target(app))
            .flatten()
            .unwrap_or((false, 255));
        if let Some(change) = typed(field, &text, opacity, shadow) {
            edit(change);
        }
    });
    state.on_choose_still(|frame| {
        super::background::choose_still(usize::try_from(frame).unwrap_or(0));
    });
    state.on_commit(|| {
        with_app(|app| {
            app.editor_edit(|s, _| {
                s.commit();
                false
            })
        });
    });
    state.on_toggle(|toggle| {
        let Some(shown) = current() else {
            return;
        };
        let change = match (toggle, &shown.style, &shown.content) {
            (InspectorToggle::Bold, Some(style), _) => Edit::Set(Property::Bold(!style.bold)),
            (InspectorToggle::Shadow, Some(style), _) => Edit::Shadow(style.shadow.is_none()),
            (
                InspectorToggle::HideUnit,
                _,
                Content::Reading {
                    number: Some((_, hidden)),
                    ..
                },
            ) => Edit::Set(Property::HideUnit(!hidden)),
            _ => return,
        };
        pick(change);
    });
    state.on_decimals(|n| pick(Edit::Set(Property::Decimals(n.clamp(0, 3) as u8))));
    state.on_align(|n| {
        let align = match n {
            0 => Align::Left,
            1 => Align::Center,
            _ => Align::Right,
        };
        pick(Edit::Set(Property::Align(align)));
    });
    state.on_open(|picker| {
        with_app(|app| {
            let Some(editor) = &mut app.editor else {
                return;
            };
            editor.session.commit();
            let state = editor.ui.global::<InspectorState>();
            if picker == InspectorPicker::Font {
                let list = editor
                    .column
                    .fonts
                    .get_or_insert_with(|| {
                        Rc::new(FontList::new(editor.ui.window().scale_factor()))
                    })
                    .clone();
                list.search("");
                state.set_fonts(ModelRc::from(list));
            }
            state.set_picker(picker);
            editor.sync(&app.shown);
        });
    });
    state.on_search(|text| {
        with_app(|app| {
            if let Some(list) = app.editor.as_ref().and_then(|e| e.column.fonts.as_ref()) {
                list.search(&text);
            }
        });
    });
    state.on_choose_source(|source| pick(Edit::Set(Property::Source(source.into()))));
    state.on_choose_format(|format| pick(Edit::Set(Property::Format(format.into()))));
    state.on_choose_font(|family| pick(Edit::Set(Property::Font(family.into()))));
    state.on_hsv(|| {
        let change = with_app(|app| {
            let (shadow, _) = target(app)?;
            let editor = app.editor.as_ref()?;
            let state = editor.ui.global::<InspectorState>();
            let colour = from_hsv(
                state.get_hue(),
                state.get_saturation(),
                state.get_value(),
                state.get_opacity(),
            );
            // Remembered, so the sync does not move the sliders under the
            // pointer.
            editor.column.colour.set(Some(colour));
            state.set_hue_colour(slint_colour(from_hsv(state.get_hue(), 1.0, 1.0, 1.0)));
            Some(coloured(colour, shadow))
        })
        .flatten();
        if let Some(change) = change {
            edit(change);
        }
    });
    state.on_swatch(|colour| {
        if let Some((shadow, a)) = with_app(|app| target(app)).flatten() {
            let colour = Rgba {
                r: colour.red(),
                g: colour.green(),
                b: colour.blue(),
                a,
            };
            pick(coloured(colour, shadow));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_picker_and_the_hex_field() {
        for (r, g, b) in [(255, 0, 0), (12, 200, 99), (255, 255, 255), (0, 0, 0)] {
            let colour = Rgba { r, g, b, a: 128 };
            let (h, s, v) = to_hsv(colour);
            assert_eq!(from_hsv(h, s, v, 128.0 / 255.0), colour);
            assert_eq!(parse_hex(&hex(colour), 128), Some(colour));
        }
        assert_eq!(parse_hex("#ff00", 255), None);
        assert_eq!(parse_hex("+12345", 255), None);
    }

    #[test]
    fn half_typed_values_are_not_applied() {
        for text in ["", "-", "abc", "inf", "nan"] {
            assert_eq!(typed(InspectorField::X, text, 255, false), None, "{text}");
        }
        // An emptied text is what the field shows, so it is what the LCD shows.
        assert_eq!(
            typed(InspectorField::Text, "", 255, false),
            Some(Edit::Set(Property::Text(String::new())))
        );
        // A zoom is typed digit by digit.
        assert_eq!(typed(InspectorField::Zoom, "15", 255, false), None);
        assert_eq!(
            typed(InspectorField::Zoom, "150", 255, false),
            Some(Edit::Zoom(1.5))
        );
        assert_eq!(
            typed(InspectorField::Size, " 40 ", 255, false),
            Some(Edit::Set(Property::Size(40.0)))
        );
    }
}
