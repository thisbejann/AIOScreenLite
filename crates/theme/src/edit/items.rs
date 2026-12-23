//! Item edits beyond moving: properties, new Items, removal, duplicates,
//! draw order and the Background. Each is one undo step.

use serde_json::{json, Map, Value};

use super::{json_number, new_id, EditError, ThemeDocument};
use crate::{Align, Placement, Rgba, TextShadow};

/// What a data source reads, for a picker's headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceGroup {
    Cpu,
    Gpu,
    Ram,
    Time,
}

/// The data sources the player reads (docs/sensors.md): group, `dataSource`
/// and the name to show. `set` refuses any other, so an edit never points a
/// widget at a reading that shows `--`.
pub const SOURCES: &[(SourceGroup, &str, &str)] = &[
    (SourceGroup::Cpu, "cpuLayout_temperature", "CPU temperature"),
    (SourceGroup::Cpu, "cpuLayout_utilization", "CPU load"),
    (SourceGroup::Cpu, "cpuLayout_powerDraw", "CPU power"),
    (SourceGroup::Gpu, "graphics_temperature", "GPU temperature"),
    (SourceGroup::Gpu, "graphics_utilization", "GPU load"),
    (SourceGroup::Gpu, "graphics_powerDraw", "GPU power"),
    (SourceGroup::Ram, "memLayout_utilization", "RAM load"),
    (SourceGroup::Ram, "memLayout_used", "RAM used"),
    (SourceGroup::Ram, "memLayout_total", "RAM total"),
    (SourceGroup::Time, "time_current", "Clock (24-hour)"),
    (SourceGroup::Time, "time_current_12h", "Clock (12-hour)"),
];

/// One property of an Item, as `set` changes it. Each touches only its own
/// fields of the Item's JSON.
#[derive(Clone, Debug, PartialEq)]
pub enum Property {
    /// `dataSource`: one of [`SOURCES`].
    Source(String),
    /// A `text` Item's fixed `text`.
    Text(String),
    /// `format`: a day.js time format.
    Format(String),
    /// `tofixCount`, 0 to 3 as the Vendor App allows.
    Decimals(u8),
    HideUnit(bool),
    /// `fontFamily`, one family.
    Font(String),
    /// `fontSize`, above 0.
    Size(f64),
    Color(Rgba),
    /// `bold` in `fontStyle`; italic and underline stay.
    Bold(bool),
    Align(Align),
    /// `textShadow`; `None` removes it. A blur the Theme gives stays.
    Shadow(Option<TextShadow>),
    /// `scale`, the same both ways, above 0.
    Scale(f64),
}

impl Property {
    /// The name `set` and errors use.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Source(_) => "source",
            Self::Text(_) => "text",
            Self::Format(_) => "format",
            Self::Decimals(_) => "decimals",
            Self::HideUnit(_) => "hideunit",
            Self::Font(_) => "font",
            Self::Size(_) => "size",
            Self::Color(_) => "color",
            Self::Bold(_) => "bold",
            Self::Align(_) => "align",
            Self::Shadow(_) => "shadow",
            Self::Scale(_) => "scale",
        }
    }

    /// The Item types this property belongs to; `None` means any but a group.
    fn types(&self) -> Option<&'static [&'static str]> {
        match self {
            Self::Source(_) => Some(&["data", "progress"]),
            Self::Text(_) => Some(&["text"]),
            Self::Format(_) | Self::Decimals(_) | Self::HideUnit(_) => Some(&["data"]),
            Self::Font(_)
            | Self::Size(_)
            | Self::Color(_)
            | Self::Bold(_)
            | Self::Align(_)
            | Self::Shadow(_) => Some(&["data", "text"]),
            Self::Scale(_) => None,
        }
    }

    fn check(&self) -> Result<(), EditError> {
        let bad = |why: &str| Err(EditError::BadValue(format!("{}: {why}", self.name())));
        match self {
            Self::Source(source) if !SOURCES.iter().any(|(_, name, _)| name == source) => {
                Err(EditError::UnknownSource(source.clone()))
            }
            Self::Decimals(n) if *n > 3 => bad("0 to 3"),
            Self::Size(n) | Self::Scale(n) if !(n.is_finite() && *n > 0.0) => {
                bad("a number above 0")
            }
            // The family is written inside quotes, as the Vendor App does.
            Self::Font(name) if name.trim().is_empty() || name.contains(['"', ',']) => {
                bad("one font family, without quotes or commas")
            }
            Self::Shadow(Some(s)) if !(s.offset_x.is_finite() && s.offset_y.is_finite()) => {
                bad("offsets must be finite numbers")
            }
            _ => Ok(()),
        }
    }

    /// Writes this property into an Item entry (`style` is its `children`).
    fn apply(&self, entry: &mut Map<String, Value>) {
        if let Self::Scale(n) = self {
            entry.insert("scale".into(), json!([json_number(*n), json_number(*n)]));
            return;
        }
        let style = style_of(entry);
        let (key, value) = match self {
            Self::Source(source) => ("dataSource", source.as_str().into()),
            Self::Text(text) => ("text", text.as_str().into()),
            Self::Format(format) => ("format", format.as_str().into()),
            Self::Decimals(n) => ("tofixCount", (*n).into()),
            Self::HideUnit(hide) => ("hideUnit", (*hide).into()),
            Self::Font(name) => ("fontFamily", format!("\"{}\"", name.trim()).into()),
            Self::Size(n) => ("fontSize", json_number(*n)),
            Self::Color(rgba) => ("color", color_text(*rgba).into()),
            Self::Align(align) => ("align", align_text(*align).into()),
            Self::Bold(bold) => {
                let mut styles: Vec<Value> = style
                    .get("fontStyle")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                styles.retain(|s| s.as_str() != Some("bold"));
                if *bold {
                    styles.push("bold".into());
                }
                ("fontStyle", Value::Array(styles))
            }
            Self::Shadow(None) => {
                style.remove("textShadow");
                return;
            }
            Self::Shadow(Some(shadow)) => {
                let mut value = style
                    .get("textShadow")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_else(|| Map::from_iter([("blurRadius".into(), 0.into())]));
                value.insert("offsetX".into(), json_number(shadow.offset_x));
                value.insert("offsetY".into(), json_number(shadow.offset_y));
                value.insert("color".into(), color_text(shadow.color).into());
                ("textShadow", Value::Object(value))
            }
            Self::Scale(_) => unreachable!("handled above"),
        };
        style.insert(key.into(), value);
    }
}

/// What `add` makes.
#[derive(Clone, Debug, PartialEq)]
pub enum NewItem {
    /// A `data` Item showing one of [`SOURCES`].
    Reading(String),
    /// A `text` Item with fixed text.
    Text(String),
}

/// Which way `reorder` moves an Item in the draw order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    /// Drawn later, over its neighbour.
    Front,
    /// Drawn earlier, under its neighbour.
    Back,
}

impl ThemeDocument {
    /// Changes properties of one Item, all in one undo step. Every property
    /// is checked first, so a refused one changes nothing. Returns the Item's
    /// full id.
    pub fn set(&mut self, query: &str, properties: &[Property]) -> Result<String, EditError> {
        let (id, item_type) = {
            let item = self.item(query)?;
            (item.id.clone(), item.item_type.clone())
        };
        let mut json = self.json.clone();
        let entry = entry_mut(&mut json, &id)?;
        let has_style = entry.get("children").is_some_and(Value::is_object);
        for property in properties {
            property.check()?;
            let fits = match property.types() {
                Some(types) => has_style && types.contains(&item_type.as_str()),
                None => item_type != "group",
            };
            if !fits {
                return Err(EditError::NotApplicable {
                    id,
                    item_type,
                    property: property.name(),
                });
            }
        }
        for property in properties {
            property.apply(entry);
        }
        self.replace_json(json)?;
        Ok(id)
    }

    /// Adds an Item on top of the others, its position at canvas `x`, `y`,
    /// with the fields the Vendor App writes for a new Item of its type.
    /// Returns the new id.
    pub fn add(&mut self, item: NewItem, x: f64, y: f64) -> Result<String, EditError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(EditError::BadPosition);
        }
        let (_, id) = new_id();
        // The Vendor App's defaults (`8085.async.js`): Arial 24, white, left;
        // a text Item also carries the editor's hidden `dataSource`.
        let (kind, label, style) = match &item {
            NewItem::Reading(source) => {
                Property::Source(source.clone()).check()?;
                let style = json!({
                    "dataSource": source,
                    "keepRatio": true,
                    "x": json_number(x),
                    "y": json_number(y),
                    "rotate": 0,
                    "align": "left",
                    "fontFamily": "Arial",
                    "fontSize": 24,
                    "color": "255,255,255,1",
                    "tofixCount": 0,
                });
                ("data", "Data", style)
            }
            NewItem::Text(text) => {
                let style = json!({
                    "dataSource": "cpuLayout_temperature",
                    "keepRatio": true,
                    "x": json_number(x),
                    "y": json_number(y),
                    "rotate": 0,
                    "text": text,
                    "align": "left",
                    "fontFamily": "Arial",
                    "fontSize": 24,
                    "color": "255,255,255,1",
                });
                ("text", "Text", style)
            }
        };
        let entry = json!({
            "id": id,
            "_chosed": false,
            "_checked": false,
            "icon": kind,
            "label": label,
            "type": kind,
            "children": style,
            "tx": 0,
            "ty": 0,
            "scale": [1, 1],
        });
        let mut json = self.json.clone();
        // A Theme with no Items may have no `children` list at all.
        if json.get("children").is_none_or(Value::is_null) {
            json["children"] = Value::Array(Vec::new());
        }
        items_mut(&mut json)?.push(entry);
        self.replace_json(json)?;
        Ok(id)
    }

    /// Deletes one Item. A group still holding Items is refused. Returns the
    /// removed Item's full id.
    pub fn remove(&mut self, query: &str) -> Result<String, EditError> {
        let id = self.item(query)?.id.clone();
        let mut json = self.json.clone();
        let items = items_mut(&mut json)?;
        if items
            .iter()
            .any(|i| i.get("parentId").and_then(Value::as_str) == Some(&id))
        {
            return Err(EditError::GroupNotEmpty(id));
        }
        let index = index_of(items, &id)?;
        items.remove(index);
        self.replace_json(json)?;
        Ok(id)
    }

    /// Copies an Item, 20 px right and down, drawn just above it. A group is
    /// refused. Returns the copy's id.
    pub fn duplicate(&mut self, query: &str) -> Result<String, EditError> {
        let id = self.item(query)?.id.clone();
        let mut json = self.json.clone();
        let items = items_mut(&mut json)?;
        let index = index_of(items, &id)?;
        let mut copy = items[index].clone();
        if copy.get("type").and_then(Value::as_str) == Some("group") {
            return Err(EditError::IsGroup(id));
        }
        let (_, new) = new_id();
        let entry = copy.as_object_mut().expect("an Item is an object");
        entry.insert("id".into(), new.as_str().into());
        if let Some(style) = entry.get_mut("children").and_then(Value::as_object_mut) {
            for key in ["x", "y"] {
                let at = style.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                style.insert(key.into(), json_number(at + 20.0));
            }
        }
        items.insert(index + 1, copy);
        self.replace_json(json)?;
        Ok(new)
    }

    /// Swaps an Item with its neighbour in the draw order. False, and no
    /// edit, when it is already frontmost or backmost.
    pub fn reorder(&mut self, query: &str, toward: Toward) -> Result<bool, EditError> {
        let id = self.item(query)?.id.clone();
        let mut json = self.json.clone();
        let items = items_mut(&mut json)?;
        let index = index_of(items, &id)?;
        let other = match toward {
            Toward::Front if index + 1 < items.len() => index + 1,
            Toward::Back if index > 0 => index - 1,
            _ => return Ok(false),
        };
        items.swap(index, other);
        self.replace_json(json)?;
        Ok(true)
    }

    /// Sets the Background to a media file (a path relative to the library,
    /// such as `media/image/x.jpg`) cropped as `placement` says, or to none.
    /// `bgConfig` keys this does not write stay. Another file drops the still
    /// frame kept for the one before.
    pub fn set_background(
        &mut self,
        src: Option<&str>,
        placement: Placement,
    ) -> Result<(), EditError> {
        finite(placement)?;
        let mut json = self.json.clone();
        match src {
            None => {
                json["bgConfig"] = json!({});
                json["bgMedia"] = json!([]);
            }
            Some(src) => {
                let aspect = self.canvas_aspect();
                let config = bg_config(&mut json);
                config.insert("src".into(), src.into());
                config.insert("unit".into(), "%".into());
                config.insert("aspect".into(), aspect.into());
                write_placement(config, placement);
                json["bgMedia"] = json!([src]);
            }
        }
        // Undo brings it back together with its file.
        let before = self.theme.background.media.as_ref().map(|m| &*m.path);
        if before != src {
            let marker = json.get_mut("aioscreenlite");
            if let Some(marker) = marker.and_then(Value::as_object_mut) {
                marker.remove("stillFrame");
            }
        }
        self.replace_json(json)
    }

    /// Moves the Background's crop window. A Theme without a Background has
    /// none to move, and stays as it is.
    pub fn set_placement(&mut self, placement: Placement) -> Result<(), EditError> {
        finite(placement)?;
        let Some(media) = &self.theme.background.media else {
            return Ok(());
        };
        let src = media.path.clone();
        let aspect = self.canvas_aspect();
        let mut json = self.json.clone();
        let config = bg_config(&mut json);
        // A video Theme may name its file in `bgMedia` alone.
        if !config.contains_key("src") {
            config.insert("src".into(), src.into());
            config.insert("unit".into(), "%".into());
            config.insert("aspect".into(), aspect.into());
        }
        write_placement(config, placement);
        self.replace_json(json)
    }

    fn canvas_aspect(&self) -> f64 {
        f64::from(self.theme.width) / f64::from(self.theme.height)
    }
}

fn finite(p: Placement) -> Result<(), EditError> {
    if [p.x, p.y, p.width, p.height].iter().all(|n| n.is_finite()) {
        Ok(())
    } else {
        Err(EditError::BadPosition)
    }
}

/// `bgConfig` as an object, made one when it is missing or something else.
fn bg_config(json: &mut Value) -> &mut Map<String, Value> {
    if !json["bgConfig"].is_object() {
        json["bgConfig"] = json!({});
    }
    json["bgConfig"].as_object_mut().expect("just made")
}

fn write_placement(config: &mut Map<String, Value>, p: Placement) {
    config.insert("x".into(), json_number(p.x));
    config.insert("y".into(), json_number(p.y));
    config.insert("width".into(), json_number(p.width));
    config.insert("height".into(), json_number(p.height));
}

pub(super) fn items_mut(json: &mut Value) -> Result<&mut Vec<Value>, EditError> {
    json.get_mut("children")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| EditError::Theme(crate::ThemeError::Invalid("no children list".into())))
}

pub(super) fn index_of(items: &[Value], id: &str) -> Result<usize, EditError> {
    items
        .iter()
        .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
        .ok_or_else(|| EditError::NoSuchItem(id.to_owned()))
}

fn entry_mut<'a>(json: &'a mut Value, id: &str) -> Result<&'a mut Map<String, Value>, EditError> {
    let items = items_mut(json)?;
    let index = index_of(items, id)?;
    Ok(items[index].as_object_mut().expect("an Item is an object"))
}

/// The Item's style object. `set` only reaches here for Item types that
/// keep one; see [`ThemeDocument::set`].
fn style_of(entry: &mut Map<String, Value>) -> &mut Map<String, Value> {
    entry
        .get_mut("children")
        .and_then(Value::as_object_mut)
        .expect("checked by the caller")
}

/// `"r,g,b,a"` with alpha 0 to 1, the way the Vendor App stores colours.
/// Three decimals bring every alpha byte back unchanged.
fn color_text(c: Rgba) -> String {
    let alpha = (f64::from(c.a) / 255.0 * 1000.0).round() / 1000.0;
    format!("{},{},{},{}", c.r, c.g, c.b, json_number(alpha))
}

fn align_text(align: Align) -> &'static str {
    match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    }
}
