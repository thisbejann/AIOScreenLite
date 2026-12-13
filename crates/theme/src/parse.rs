use serde_json::Value;

use crate::{
    Align, Background, Bar, Border, Media, MediaKind, Placement, Rgba, TextShadow, Theme,
    ThemeError, Widget, WidgetKind,
};

/// Parses the text of one Vendor App Theme file.
pub fn parse_theme(json: &str) -> Result<Theme, ThemeError> {
    let root: Value =
        serde_json::from_str(json).map_err(|err| ThemeError::Invalid(err.to_string()))?;
    let size = |key: &str| {
        root.get(key)
            .and_then(Value::as_f64)
            .filter(|n| *n >= 1.0)
            .map(|n| n as u32)
            .ok_or_else(|| ThemeError::Invalid(format!("missing {key}")))
    };
    let id = text_of(&root, "id").ok_or_else(|| ThemeError::Invalid("missing id".into()))?;
    let widgets = root
        .get("children")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(widget).collect())
        .unwrap_or_default();
    Ok(Theme {
        label: text_of(&root, "label").unwrap_or_else(|| id.clone()),
        id,
        width: size("deviceWidth")?,
        height: size("deviceHeight")?,
        background: background(&root),
        widgets,
        preview: text_of(&root, "preView").filter(|p| !p.is_empty()),
    })
}

fn background(root: &Value) -> Background {
    let config = root.get("bgConfig");
    // `bgConfig.src` is what is shown; `bgMedia` lists the media the Theme
    // owns and is all there is for video Themes, whose `bgConfig` is empty.
    let src = config
        .and_then(|c| text_of(c, "src"))
        .or_else(|| {
            root.get("bgMedia")
                .and_then(Value::as_array)
                .and_then(|list| list.first())
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|s| !s.is_empty());
    // Bounded: a Theme saying "width": 5000 would ask for a picture of
    // billions of pixels. Four times the canvas is more zoom than the Vendor
    // App's editor makes.
    let percent = |key: &str, default: f64, min: f64| {
        config
            .and_then(|c| c.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(default)
            .clamp(min, MAX_PLACEMENT_PERCENT)
    };
    Background {
        media: src.map(|path| Media {
            kind: media_kind(&path),
            path,
        }),
        placement: Placement {
            x: percent("x", 0.0, -MAX_PLACEMENT_PERCENT),
            y: percent("y", 0.0, -MAX_PLACEMENT_PERCENT),
            width: percent("width", 100.0, 0.0),
            height: percent("height", 100.0, 0.0),
        },
    }
}

/// The largest Background size (and offset) a Theme may give, in percent of
/// the canvas.
pub const MAX_PLACEMENT_PERCENT: f64 = 400.0;

fn media_kind(path: &str) -> MediaKind {
    let lower = path.to_ascii_lowercase();
    if [".mp4", ".webm", ".mov", ".mkv"]
        .iter()
        .any(|ext| lower.ends_with(ext))
    {
        MediaKind::Video
    } else if lower.ends_with(".gif") {
        MediaKind::Animation
    } else {
        MediaKind::Image
    }
}

fn widget(entry: &Value) -> Option<Widget> {
    let style = entry.get("children").filter(|c| c.is_object())?;
    let source = text_of(style, "dataSource");
    // A `text` widget is a fixed label even when it carries the editor's
    // default `dataSource`; only `data` widgets show readings.
    let kind = match entry.get("type").and_then(Value::as_str)? {
        "data" => WidgetKind::Data,
        "text" => WidgetKind::Text,
        "progress" => bar(style).map_or(WidgetKind::Other, WidgetKind::Progress),
        _ => WidgetKind::Other,
    };
    let scale = match entry.get("scale") {
        Some(Value::Array(list)) => list.first().and_then(Value::as_f64),
        Some(other) => other.as_f64(),
        None => None,
    }
    .unwrap_or(1.0);
    Some(Widget {
        kind,
        source,
        text: text_of(style, "text").unwrap_or_default(),
        x: number(style, "x", 0.0) + number(entry, "tx", 0.0),
        y: number(style, "y", 0.0) + number(entry, "ty", 0.0),
        scale,
        align: match style.get("align").and_then(Value::as_str) {
            Some("right") => Align::Right,
            Some("center") => Align::Center,
            _ => Align::Left,
        },
        font_families: text_of(style, "fontFamily")
            .map(|list| {
                list.split(',')
                    .map(|name| name.trim().trim_matches(['"', '\'']).to_owned())
                    .filter(|name| !name.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        font_size: number(style, "fontSize", 24.0),
        bold: style
            .get("fontStyle")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|s| s.as_str() == Some("bold"))),
        color: style
            .get("color")
            .and_then(Value::as_str)
            .and_then(color)
            .unwrap_or(Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            }),
        shadow: style.get("textShadow").and_then(shadow),
        format: text_of(style, "format"),
        decimals: number(style, "tofixCount", 0.0).max(0.0) as usize,
        hide_unit: style
            .get("hideUnit")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn number(value: &Value, key: &str, default: f64) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(default)
}

/// The Vendor App draws a `progress` widget as a box in `trailColor` holding
/// a window, as wide as the reading's share, onto a left-to-right gradient
/// (`6857.async.js` in its UI bundle). A rotated bar is not drawn yet.
fn bar(style: &Value) -> Option<Bar> {
    if number(style, "rotate", 0.0) != 0.0 {
        return None;
    }
    let color_at = |key: &str| style.get(key).and_then(Value::as_str).and_then(color);
    let stops: Vec<Rgba> = style
        .get("borderBgColor")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|c| color(c.as_str()?)).collect())
        .unwrap_or_default();
    let first = stops.first().copied().unwrap_or(Rgba::TRANSPARENT);
    // `single` paints the first colour only; `normal` (and `cut`, a stepped
    // bar this player draws plain) run from the first colour to the second.
    let last = match style.get("borderBgType").and_then(Value::as_str) {
        Some("single") => first,
        _ => stops.get(1).copied().unwrap_or(first),
    };
    let range = style.get("dataRange").and_then(Value::as_array);
    let bound = |i: usize, default: f64| {
        range
            .and_then(|r| r.get(i))
            .and_then(Value::as_f64)
            .unwrap_or(default)
    };
    let border_width = number(style, "borderWidth", 0.0);
    Some(Bar {
        width: number(style, "width", 100.0).max(0.0),
        height: number(style, "height", 100.0).max(0.0),
        radius: number(style, "borderRadius", 0.0).max(0.0),
        range: (bound(0, 0.0), bound(1, 100.0)),
        trail: color_at("trailColor").unwrap_or(Rgba::TRANSPARENT),
        fill: (first, last),
        border: (border_width > 0.0).then(|| Border {
            width: border_width,
            color: color_at("borderColor").unwrap_or(Rgba::TRANSPARENT),
        }),
    })
}

fn shadow(value: &Value) -> Option<TextShadow> {
    let number = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    Some(TextShadow {
        offset_x: number("offsetX"),
        offset_y: number("offsetY"),
        color: color(value.get("color")?.as_str()?)?,
    })
}

/// `"r,g,b"` or `"r,g,b,a"`, the way the Vendor App stores colours.
fn color(text: &str) -> Option<Rgba> {
    let parts: Vec<f64> = text
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    let channel = |n: f64| n.clamp(0.0, 255.0).round() as u8;
    match parts[..] {
        [r, g, b] => Some(Rgba {
            r: channel(r),
            g: channel(g),
            b: channel(b),
            a: 255,
        }),
        [r, g, b, a] => Some(Rgba {
            r: channel(r),
            g: channel(g),
            b: channel(b),
            a: channel(a * 255.0),
        }),
        _ => None,
    }
}

fn text_of(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}
