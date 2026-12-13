//! `aioscreen theme show|move`: reading and editing a Theme file, no LCD needed.

use aioscreen_theme::{Library, ThemeDocument, Widget, WidgetKind};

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
}

pub fn run(command: ThemeCommand, library: &Library) -> Result<(), String> {
    match command {
        ThemeCommand::Show { theme } => {
            let doc = open(library, &theme)?;
            show(&doc);
            Ok(())
        }
        ThemeCommand::Move { theme, item, x, y } => {
            let mut doc = open(library, &theme)?;
            let label = doc.theme().label.clone();
            let id = doc.move_item(&item, x, y).map_err(|e| e.to_string())?;
            let short = short_id(&id);
            let saved = doc.save().map_err(|e| e.to_string())?;
            println!(
                "moved {short} to {},{} in \"{label}\"",
                position(x),
                position(y)
            );
            if saved.copied {
                let file = saved.path.file_name().unwrap_or_default().to_string_lossy();
                println!("saved as Edited Copy \"{}\" ({file})", saved.label);
            }
            Ok(())
        }
    }
}

fn open(library: &Library, name: &str) -> Result<ThemeDocument, String> {
    let path = library.theme_file(name).map_err(|e| e.to_string())?;
    ThemeDocument::open(path).map_err(|e| e.to_string())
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
