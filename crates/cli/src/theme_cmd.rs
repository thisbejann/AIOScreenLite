//! `aioscreen theme show|move|set|add|remove`: reading and editing a Theme
//! file, no LCD needed.

use aioscreen_theme::{
    Align, Library, NewItem, Property, Rgba, TextShadow, ThemeDocument, Widget, WidgetKind,
};

pub enum ThemeCommand {
    Show {
        theme: String,
    },
    Move {
        theme: String,
        item: String,
        x: f64,
        y: f64,
    },
    Set {
        theme: String,
        item: String,
        properties: Vec<Property>,
    },
    Add {
        theme: String,
        item: NewItem,
        /// Canvas position; the canvas centre when left out.
        at: Option<(f64, f64)>,
    },
    Remove {
        theme: String,
        item: String,
    },
}

/// Reads `theme <command> …` from the operands after `theme`.
pub fn parse(operands: &mut impl Iterator<Item = String>) -> Result<ThemeCommand, String> {
    let command = operands
        .next()
        .ok_or("theme needs show, move, set, add or remove")?;
    Ok(match command.as_str() {
        "show" => ThemeCommand::Show {
            theme: need(operands, &command, "a Theme name")?,
        },
        "move" => ThemeCommand::Move {
            theme: need(operands, &command, "a Theme name")?,
            item: need(operands, &command, "an Item")?,
            x: coordinate(&need(operands, &command, "x and y")?)?,
            y: coordinate(&need(operands, &command, "x and y")?)?,
        },
        "set" => {
            let theme = need(operands, &command, "a Theme name")?;
            let item = need(operands, &command, "an Item")?;
            let properties = operands
                .by_ref()
                .map(|pair| property(&pair))
                .collect::<Result<Vec<_>, _>>()?;
            if properties.is_empty() {
                return Err("theme set needs at least one <property>=<value>".into());
            }
            ThemeCommand::Set {
                theme,
                item,
                properties,
            }
        }
        "add" => {
            let theme = need(operands, &command, "a Theme name")?;
            let item = match need(operands, &command, "reading or text")?.as_str() {
                "reading" => NewItem::Reading(need(operands, &command, "a data source")?),
                "text" => NewItem::Text(need(operands, &command, "the text")?),
                other => return Err(format!("theme add makes a reading or text, not {other}")),
            };
            let at = match operands.next() {
                None => None,
                Some(x) => Some((
                    coordinate(&x)?,
                    coordinate(&operands.next().ok_or("theme add needs x and y")?)?,
                )),
            };
            ThemeCommand::Add { theme, item, at }
        }
        "remove" => ThemeCommand::Remove {
            theme: need(operands, &command, "a Theme name")?,
            item: need(operands, &command, "an Item")?,
        },
        other => return Err(format!("unknown theme command {other}")),
    })
}

fn need(
    operands: &mut impl Iterator<Item = String>,
    command: &str,
    what: &str,
) -> Result<String, String> {
    operands
        .next()
        .ok_or_else(|| format!("theme {command} needs {what}"))
}

pub fn run(command: ThemeCommand, library: &Library) -> Result<(), String> {
    let err = |e: aioscreen_theme::EditError| e.to_string();
    match command {
        ThemeCommand::Show { theme } => {
            show(&open(library, &theme)?);
            Ok(())
        }
        ThemeCommand::Move { theme, item, x, y } => {
            let mut doc = open(library, &theme)?;
            let id = doc.move_item(&item, x, y).map_err(err)?;
            save(
                doc,
                &format!("moved {} to {},{}", short_id(&id), position(x), position(y)),
            )
        }
        ThemeCommand::Set {
            theme,
            item,
            properties,
        } => {
            let mut doc = open(library, &theme)?;
            let id = doc.set(&item, &properties).map_err(err)?;
            let names: Vec<&str> = properties.iter().map(Property::name).collect();
            save(
                doc,
                &format!("set {} of {}", names.join(", "), short_id(&id)),
            )
        }
        ThemeCommand::Add { theme, item, at } => {
            let mut doc = open(library, &theme)?;
            let canvas = doc.theme();
            let (x, y) = at.unwrap_or((
                f64::from(canvas.width) / 2.0,
                f64::from(canvas.height) / 2.0,
            ));
            let what = match &item {
                NewItem::Reading(source) => format!("reading of {source}"),
                NewItem::Text(text) => format!("text \"{text}\""),
            };
            let id = doc.add(item, x, y).map_err(err)?;
            save(
                doc,
                &format!(
                    "added {what} as {} at {},{}",
                    short_id(&id),
                    position(x),
                    position(y)
                ),
            )
        }
        ThemeCommand::Remove { theme, item } => {
            let mut doc = open(library, &theme)?;
            let id = doc.remove(&item).map_err(err)?;
            save(doc, &format!("removed {}", short_id(&id)))
        }
    }
}

fn open(library: &Library, name: &str) -> Result<ThemeDocument, String> {
    let path = library.theme_file(name).map_err(|e| e.to_string())?;
    ThemeDocument::open(path).map_err(|e| e.to_string())
}

/// Saves an edited document and says what changed, and where it went.
fn save(mut doc: ThemeDocument, done: &str) -> Result<(), String> {
    let label = doc.theme().label.clone();
    let saved = doc.save().map_err(|e| e.to_string())?;
    println!("{done} in \"{label}\"");
    if saved.copied {
        let file = saved.path.file_name().unwrap_or_default().to_string_lossy();
        println!("saved as Edited Copy \"{}\" ({file})", saved.label);
    }
    Ok(())
}

/// One `<property>=<value>` of `theme set`.
fn property(pair: &str) -> Result<Property, String> {
    let (name, value) = pair
        .split_once('=')
        .ok_or_else(|| format!("expected <property>=<value>, not {pair}"))?;
    let number = |what: &str| {
        value
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("{name} takes {what}, not {value}"))
    };
    Ok(match name {
        "source" => Property::Source(value.to_owned()),
        "text" => Property::Text(value.to_owned()),
        "format" => Property::Format(value.to_owned()),
        "decimals" => Property::Decimals(
            value
                .parse()
                .map_err(|_| format!("decimals takes 0 to 3, not {value}"))?,
        ),
        "hideunit" => Property::HideUnit(switch(name, value)?),
        "font" => Property::Font(value.to_owned()),
        "size" => Property::Size(number("a number")?),
        "color" => Property::Color(color(value)?),
        "bold" => Property::Bold(switch(name, value)?),
        "align" => Property::Align(match value {
            "left" => Align::Left,
            "center" => Align::Center,
            "right" => Align::Right,
            _ => return Err(format!("align takes left, center or right, not {value}")),
        }),
        "shadow" => Property::Shadow(shadow(value)?),
        "scale" => Property::Scale(number("a number")?),
        _ => {
            return Err(format!(
                "unknown property {name}; set takes source, text, format, decimals, \
                 hideunit, font, size, color, bold, align, shadow and scale"
            ))
        }
    })
}

fn switch(name: &str, value: &str) -> Result<bool, String> {
    match value {
        "true" | "on" | "yes" => Ok(true),
        "false" | "off" | "no" => Ok(false),
        _ => Err(format!("{name} takes true or false, not {value}")),
    }
}

/// `#rrggbb`, `#rrggbbaa`, or the Vendor App's `r,g,b` / `r,g,b,a` (alpha 0
/// to 1).
fn color(text: &str) -> Result<Rgba, String> {
    let bad = || format!("a colour is #rrggbb[aa] or r,g,b[,a], not {text}");
    if let Some(hex) = text.strip_prefix('#') {
        let byte = |i: usize| {
            hex.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(bad)
        };
        return match hex.len() {
            6 | 8 => Ok(Rgba {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: if hex.len() == 8 { byte(6)? } else { 255 },
            }),
            _ => Err(bad()),
        };
    }
    let parts: Vec<f64> = text
        .split(',')
        .map(|p| p.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect::<Option<_>>()
        .ok_or_else(bad)?;
    let channel = |n: f64| (0.0..=255.0).contains(&n).then_some(n.round() as u8);
    let (rgb, alpha) = match parts[..] {
        [r, g, b] => ([r, g, b], 1.0),
        [r, g, b, a] => ([r, g, b], a),
        _ => return Err(bad()),
    };
    if !(0.0..=1.0).contains(&alpha) {
        return Err(bad());
    }
    Ok(Rgba {
        r: channel(rgb[0]).ok_or_else(bad)?,
        g: channel(rgb[1]).ok_or_else(bad)?,
        b: channel(rgb[2]).ok_or_else(bad)?,
        a: (alpha * 255.0).round() as u8,
    })
}

/// `none`, or `<dx>,<dy>,<colour>`.
fn shadow(text: &str) -> Result<Option<TextShadow>, String> {
    if text == "none" {
        return Ok(None);
    }
    let bad = || format!("shadow is none or <dx>,<dy>,<colour>, not {text}");
    let mut parts = text.splitn(3, ',');
    let mut offset = || {
        parts
            .next()
            .and_then(|n| n.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite())
            .ok_or_else(bad)
    };
    let (offset_x, offset_y) = (offset()?, offset()?);
    Ok(Some(TextShadow {
        offset_x,
        offset_y,
        color: color(parts.next().ok_or_else(bad)?)?,
    }))
}

fn show(doc: &ThemeDocument) {
    let theme = doc.theme();
    let file = doc.path().file_name().unwrap_or_default().to_string_lossy();
    println!("\"{}\"  {}  {file}", theme.label, theme.id);
    println!(
        "{:<8} {:<9} {:<28} {:>8} {:>8} {:>6}",
        "item", "type", "shows", "x", "y", "scale"
    );
    for item in &theme.widgets {
        println!(
            "{:<8} {:<9} {:<28} {:>8} {:>8} {:>6}",
            short_id(&item.id),
            item.item_type,
            shows(item),
            position(item.x),
            position(item.y),
            scale(item)
        );
    }
}

/// One number, or `x×y` when the Item is stretched.
fn scale(item: &Widget) -> String {
    if item.scale == item.scale_y {
        format!("{:.2}", item.scale)
    } else {
        format!("{:.2}×{:.2}", item.scale, item.scale_y)
    }
}

fn shows(item: &Widget) -> String {
    match item.kind {
        WidgetKind::Text => format!("\"{}\"", item.text),
        _ => item.source.clone().unwrap_or_default(),
    }
}

/// The part of an Item id after its timestamp.
fn short_id(id: &str) -> &str {
    id.rsplit_once('_').map_or(id, |(_, short)| short)
}

fn position(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n:.1}")
    }
}

fn coordinate(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("a position is a number, not {text}"))
}
