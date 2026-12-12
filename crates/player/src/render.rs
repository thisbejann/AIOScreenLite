use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use aioscreen_theme::{Align, Rgba, Theme, Widget, WidgetKind};
use image::{Rgb, RgbImage};

use crate::timefmt::format_time;
use crate::{FontBook, LocalTime, SensorSource};

/// What a widget shows right now. Readings the source cannot give show "--".
pub fn widget_text(widget: &Widget, time: &LocalTime, sensors: &mut dyn SensorSource) -> String {
    match widget.kind {
        WidgetKind::Text => widget.text.clone(),
        WidgetKind::Data => {
            let source = widget.source.as_deref().unwrap_or("");
            match source {
                "time_current" => format_time(
                    time,
                    widget.format.as_deref().unwrap_or("YYYY/MM/DD HH:mm:ss"),
                ),
                "time_current_12h" => format_time(
                    time,
                    widget.format.as_deref().unwrap_or("YYYY/MM/DD h:mm:ss A"),
                ),
                _ => match sensors.read(source) {
                    Some(value) => {
                        let unit = if widget.hide_unit {
                            ""
                        } else {
                            unit_of(source)
                        };
                        format!("{value:.*}{unit}", widget.decimals)
                    }
                    None => "--".to_owned(),
                },
            }
        }
        WidgetKind::Other => String::new(),
    }
}

fn unit_of(source: &str) -> &'static str {
    match source.rsplit('_').next() {
        Some("temperature") => "°C",
        Some("utilization") => "%",
        Some("powerDraw") => "W",
        Some("fanSpeed") => "RPM",
        Some("used") | Some("total") => "GB",
        _ => "",
    }
}

struct Drawn {
    widget: Widget,
    font: Option<FontArc>,
}

/// Draws a Theme's widgets over a Background at the LCD's frame size.
pub struct Renderer {
    drawn: Vec<Drawn>,
    ratio: f64,
}

impl Renderer {
    /// `frame_width` is the width of the frames sent to the LCD; the Theme's
    /// coordinates are scaled by it over the Theme's own width.
    pub fn new(theme: &Theme, frame_width: u32, fonts: &mut FontBook) -> Self {
        let drawn = theme
            .widgets
            .iter()
            .filter(|w| w.kind != WidgetKind::Other)
            .map(|widget| Drawn {
                font: fonts.resolve(&widget.font_families),
                widget: widget.clone(),
            })
            .collect();
        Self {
            drawn,
            ratio: f64::from(frame_width) / f64::from(theme.width),
        }
    }

    /// The drawn widgets, in drawing order.
    pub fn widgets(&self) -> impl Iterator<Item = &Widget> {
        self.drawn.iter().map(|d| &d.widget)
    }

    /// The texts of all drawn widgets for this moment.
    pub fn texts(&self, time: &LocalTime, sensors: &mut dyn SensorSource) -> Vec<String> {
        self.widgets()
            .map(|w| widget_text(w, time, sensors))
            .collect()
    }

    /// A copy of `background` with every widget's text drawn on it.
    pub fn draw(&self, background: &RgbImage, texts: &[String]) -> RgbImage {
        let mut frame = background.clone();
        for (drawn, text) in self.drawn.iter().zip(texts) {
            let Some(font) = &drawn.font else { continue };
            let w = &drawn.widget;
            let (x, y) = (w.x * self.ratio, w.y * self.ratio);
            let base = (w.font_size * self.ratio) as f32;
            // The Vendor App scales the whole element about its centre, so a
            // scaled widget grows around the middle of its unscaled box.
            let (width, height) = text_box(font, base, text);
            let left = match w.align {
                Align::Left => x as f32,
                Align::Center => x as f32 - width / 2.0,
                Align::Right => x as f32 - width,
            };
            let scale = w.scale as f32;
            let (cx, cy) = (left + width / 2.0, y as f32 + height / 2.0);
            let size = base * scale;
            let origin = (
                f64::from(cx - width * scale / 2.0),
                f64::from(cy - height * scale / 2.0),
            );
            if let Some(shadow) = w.shadow {
                let (dx, dy) = (shadow.offset_x * self.ratio, shadow.offset_y * self.ratio);
                draw_text(
                    &mut frame,
                    font,
                    size,
                    text,
                    (origin.0 + dx, origin.1 + dy),
                    shadow.color,
                );
            }
            draw_text(&mut frame, font, size, text, origin, w.color);
        }
        frame
    }
}

/// Width and line height of `text` at `size` pixels.
fn text_box(font: &FontArc, size: f32, text: &str) -> (f32, f32) {
    let scaled = font.as_scaled(PxScale::from(size));
    let width = text
        .chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum();
    (width, scaled.ascent() - scaled.descent())
}

/// Draws `text` with the top-left of its line box at `(left, top)`.
fn draw_text(
    frame: &mut RgbImage,
    font: &FontArc,
    size: f32,
    text: &str,
    (left, top): (f64, f64),
    color: Rgba,
) {
    let scaled = font.as_scaled(PxScale::from(size));
    let baseline = top as f32 + scaled.ascent();
    let mut pen = left as f32;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        let glyph = id.with_scale_and_position(scaled.scale(), ab_glyph::point(pen, baseline));
        pen += scaled.h_advance(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let px = bounds.min.x as i64 + i64::from(gx);
            let py = bounds.min.y as i64 + i64::from(gy);
            if px < 0 || py < 0 || px >= i64::from(frame.width()) || py >= i64::from(frame.height())
            {
                return;
            }
            let alpha = coverage * f32::from(color.a) / 255.0;
            let Rgb([r, g, b]) = *frame.get_pixel(px as u32, py as u32);
            let mix = |back: u8, front: u8| {
                (f32::from(back) + (f32::from(front) - f32::from(back)) * alpha).round() as u8
            };
            frame.put_pixel(
                px as u32,
                py as u32,
                Rgb([mix(r, color.r), mix(g, color.g), mix(b, color.b)]),
            );
        });
    }
}
