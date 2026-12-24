use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::cell::RefCell;
use std::fmt;

use aioscreen_theme::{Align, Bar, BarFill, Rgba, Theme, Widget, WidgetKind, STEPS};
use image::{GrayImage, Rgb, RgbImage};

use crate::shapes::{arc_bounds, arc_units, block_bounds, paint_arc, paint_block, Painted};
use crate::timefmt::format_time;
use crate::{FontBook, LocalTime, Rotation, SensorSource};

/// What one widget shows at a moment.
#[derive(Clone, Debug, PartialEq)]
pub enum Sample {
    Text(String),
    /// The share of a bar or arc filled, 0 to 1, or `None` with no reading:
    /// it then shows its trail alone.
    Fill(Option<f64>),
}

impl fmt::Display for Sample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Fill(Some(share)) => write!(f, "bar {:.0}%", share * 100.0),
            Self::Fill(None) => f.write_str("bar --"),
        }
    }
}

/// What a widget shows right now.
pub fn sample(widget: &Widget, time: &LocalTime, sensors: &mut dyn SensorSource) -> Sample {
    let mut reading = || widget.source.as_deref().and_then(|s| sensors.read(s));
    match &widget.kind {
        WidgetKind::Progress(bar) => Sample::Fill(reading().map(|value| bar.fill_of(value))),
        WidgetKind::Arc(arc) => Sample::Fill(reading().map(|value| arc.fill_of(value))),
        _ => Sample::Text(widget_text(widget, time, sensors)),
    }
}

/// The format a time source is shown in when its Item gives none, or `None`
/// for a source that is not a time.
pub fn default_time_format(source: &str) -> Option<&'static str> {
    match source {
        "time_current" => Some("YYYY/MM/DD HH:mm:ss"),
        "time_current_12h" => Some("YYYY/MM/DD h:mm:ss A"),
        _ => None,
    }
}

/// The text a widget shows right now. Readings the source cannot give show "--".
pub fn widget_text(widget: &Widget, time: &LocalTime, sensors: &mut dyn SensorSource) -> String {
    match widget.kind {
        WidgetKind::Text => widget.text.clone(),
        WidgetKind::Data => {
            let source = widget.source.as_deref().unwrap_or("");
            if let Some(default) = default_time_format(source) {
                return format_time(time, widget.format.as_deref().unwrap_or(default));
            }
            match sensors.read(source) {
                Some(value) => {
                    let unit = if widget.hide_unit {
                        ""
                    } else {
                        unit_of(source)
                    };
                    format!("{value:.*}{unit}", widget.decimals)
                }
                None => "--".to_owned(),
            }
        }
        WidgetKind::Progress(_) | WidgetKind::Arc(_) | WidgetKind::Block(_) | WidgetKind::Other => {
            String::new()
        }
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

/// A rectangle on the Theme's canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Where a bar sits on the Theme's canvas: like text, the box is scaled
/// about its centre.
fn bar_box(w: &Widget, bar: &Bar) -> Bounds {
    let (width, height) = (bar.width * w.scale, bar.height * w.scale_y);
    Bounds {
        left: w.x + bar.width / 2.0 - width / 2.0,
        top: w.y + bar.height / 2.0 - height / 2.0,
        width,
        height,
    }
}

struct TextPlace {
    size: f32,
    origin: (f64, f64),
    width: f32,
    height: f32,
}

struct Drawn {
    widget: Widget,
    font: Option<FontArc>,
    /// An arc or a block as last drawn, and the sample it was drawn for.
    painted: RefCell<Option<(Sample, Painted)>>,
}

impl Drawn {
    /// Lays an arc or a block over `frame`, worked out by `paint` only when
    /// its sample or the frame's size is not that of the last time.
    fn lay_over(&self, frame: &mut RgbImage, sample: &Sample, paint: impl FnOnce() -> Painted) {
        let mut painted = self.painted.borrow_mut();
        let size = frame.dimensions();
        let kept = painted.take().filter(|(s, p)| s == sample && p.fits(size));
        let (_, shape) = painted.insert(kept.unwrap_or_else(|| (sample.clone(), paint())));
        shape.lay_over(frame);
    }
}

/// Draws a Theme's widgets over a Background at the LCD's frame size.
pub struct Renderer {
    drawn: Vec<Drawn>,
    ratio: f64,
    rotation: Rotation,
    /// The widgets turned, kept until a sample changes: a video changes its
    /// Background many times a second and its widgets about once.
    overlay: RefCell<Option<Overlay>>,
}

/// Turned widgets, ready to lay over a Background turned as far.
struct Overlay {
    samples: Vec<Sample>,
    /// What the widgets add to each channel.
    paint: RgbImage,
    /// The share of the Background that shows through, 255 being all of it.
    clear: RgbImage,
}

impl Overlay {
    fn lay_over(&self, background: &RgbImage) -> RgbImage {
        let mut frame = background.clone();
        let layers = self.paint.iter().zip(self.clear.iter());
        for (level, (&paint, &clear)) in frame.iter_mut().zip(layers) {
            let through = (u16::from(*level) * u16::from(clear) + 127) / 255;
            *level = (through + u16::from(paint)).min(255) as u8;
        }
        frame
    }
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
                font: match widget.kind {
                    WidgetKind::Progress(_) | WidgetKind::Arc(_) | WidgetKind::Block(_) => None,
                    _ => fonts.resolve(&widget.font_families, widget.bold),
                },
                widget: widget.clone(),
                painted: RefCell::new(None),
            })
            .collect();
        Self {
            drawn,
            ratio: f64::from(frame_width) / f64::from(theme.width),
            rotation: Rotation::NONE,
            overlay: RefCell::new(None),
        }
    }

    /// Draws the widgets turned by `rotation`, for Backgrounds already turned.
    pub fn turned(mut self, rotation: Rotation) -> Self {
        self.rotation = rotation;
        self
    }

    /// The drawn widgets, in drawing order.
    pub fn widgets(&self) -> impl Iterator<Item = &Widget> {
        self.drawn.iter().map(|d| &d.widget)
    }

    /// What every drawn widget shows at this moment.
    pub fn samples(&self, time: &LocalTime, sensors: &mut dyn SensorSource) -> Vec<Sample> {
        self.widgets()
            .map(|w| {
                // Snap the fill to what can be seen, whole pixels or whole
                // steps: a static Theme sends a frame only when a sample
                // changes, so a reading that moves less costs nothing.
                let units = match &w.kind {
                    WidgetKind::Progress(bar) => match bar.fill {
                        BarFill::Gradient(..) => self.fill_width(w, bar),
                        BarFill::Steps(_) => STEPS as f64,
                    },
                    WidgetKind::Arc(arc) => arc_units(w, arc, self.ratio),
                    _ => 1.0,
                }
                .max(1.0);
                match sample(w, time, sensors) {
                    Sample::Fill(Some(share)) => {
                        Sample::Fill(Some((share * units).round() / units))
                    }
                    other => other,
                }
            })
            .collect()
    }

    /// A copy of `background` with every widget drawn on it.
    pub fn draw(&self, background: &RgbImage, samples: &[Sample]) -> RgbImage {
        if self.rotation.is_none() || self.drawn.is_empty() {
            return self.draw_upright(background, samples);
        }
        let mut overlay = self.overlay.borrow_mut();
        let fresh = overlay.as_ref().is_some_and(|o| {
            o.samples == samples && o.paint.dimensions() == background.dimensions()
        });
        if !fresh {
            *overlay = Some(self.overlay(background.dimensions(), samples));
        }
        overlay.as_ref().expect("set above").lay_over(background)
    }

    /// Draws the widgets on black and on white: black shows what they add,
    /// and the difference how much of the Background they let through.
    fn overlay(&self, (width, height): (u32, u32), samples: &[Sample]) -> Overlay {
        let on = |level| {
            let canvas = RgbImage::from_pixel(width, height, Rgb([level; 3]));
            self.draw_upright(&canvas, samples)
        };
        let (paint, mut clear) = (on(0), on(255));
        for (white, black) in clear.iter_mut().zip(paint.iter()) {
            *white = white.saturating_sub(*black);
        }
        Overlay {
            samples: samples.to_vec(),
            paint: self.rotation.turn(paint),
            clear: self.rotation.turn_over(clear, 255),
        }
    }

    fn draw_upright(&self, background: &RgbImage, samples: &[Sample]) -> RgbImage {
        let mut frame = background.clone();
        let size = frame.dimensions();
        for (drawn, sample) in self.drawn.iter().zip(samples) {
            let w = &drawn.widget;
            let text = match (&w.kind, sample) {
                (WidgetKind::Progress(bar), Sample::Fill(share)) => {
                    self.draw_bar(&mut frame, w, bar, share.unwrap_or(0.0));
                    continue;
                }
                (WidgetKind::Arc(arc), Sample::Fill(share)) => {
                    let share = share.unwrap_or(0.0);
                    let paint = || paint_arc(size, w, arc, share, self.ratio);
                    drawn.lay_over(&mut frame, sample, paint);
                    continue;
                }
                (WidgetKind::Block(block), _) => {
                    let paint = || paint_block(size, w, block, self.ratio);
                    drawn.lay_over(&mut frame, sample, paint);
                    continue;
                }
                (_, Sample::Text(text)) => text,
                _ => continue,
            };
            let Some(font) = &drawn.font else { continue };
            let place = self.place_text(w, font, text);
            let (size, origin) = (place.size, place.origin);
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

    /// Where a text widget's line box lands on the frame, and its size.
    fn place_text(&self, w: &Widget, font: &FontArc, text: &str) -> TextPlace {
        let (x, mut y) = (w.x * self.ratio, w.y * self.ratio);
        let base = (w.font_size * self.ratio) as f32;
        // The Vendor App's lines include the font's line gap, half of it above
        // the letters. Readings have it too, but are drawn without it: they are
        // mostly scaled up a lot, and there its rounding of the font's measures
        // to whole pixels takes about as much back.
        if w.kind == WidgetKind::Text {
            y += f64::from(font.as_scaled(PxScale::from(base)).line_gap()) / 2.0;
        }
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
        let origin = (
            f64::from(cx - width * scale / 2.0),
            f64::from(cy - height * scale / 2.0),
        );
        TextPlace {
            size: base * scale,
            origin,
            width: width * scale,
            height: height * scale,
        }
    }

    /// The box each drawn widget covers, in the Theme's own coordinates,
    /// in drawing order (the order of [`Renderer::widgets`]).
    pub fn bounds(&self, samples: &[Sample]) -> Vec<Bounds> {
        self.drawn
            .iter()
            .zip(samples)
            .map(|(drawn, sample)| {
                let w = &drawn.widget;
                match (&w.kind, sample, &drawn.font) {
                    (WidgetKind::Progress(bar), _, _) => bar_box(w, bar),
                    (WidgetKind::Arc(arc), _, _) => arc_bounds(w, arc),
                    (WidgetKind::Block(block), _, _) => block_bounds(w, block),
                    (_, Sample::Text(text), Some(font)) => {
                        let p = self.place_text(w, font, text);
                        Bounds {
                            left: p.origin.0 / self.ratio,
                            top: p.origin.1 / self.ratio,
                            width: f64::from(p.width) / self.ratio,
                            height: f64::from(p.height) / self.ratio,
                        }
                    }
                    _ => Bounds {
                        left: w.x,
                        top: w.y,
                        width: 0.0,
                        height: 0.0,
                    },
                }
            })
            .collect()
    }

    /// How many frame pixels wide a bar's fill is when full: the box less
    /// its border on both sides.
    fn fill_width(&self, w: &Widget, bar: &Bar) -> f64 {
        let border = bar.border.map_or(0.0, |b| b.width);
        (bar.width - 2.0 * border).max(0.0) * self.ratio * w.scale
    }

    /// Trail and gradient, or steps, then border, each clipped to the
    /// rounded box. Like text, the box is scaled about its centre by the
    /// editor scale.
    fn draw_bar(&self, frame: &mut RgbImage, w: &Widget, bar: &Bar, share: f64) {
        let k = self.ratio * w.scale;
        let ky = self.ratio * w.scale_y;
        let b = bar_box(w, bar);
        let (left, top) = (b.left * self.ratio, b.top * self.ratio);
        let (width, height) = (b.width * self.ratio, b.height * self.ratio);
        // A non-uniform scale makes CSS corners elliptical; the smaller
        // axis keeps them inside the box.
        let radius = bar.radius * k.min(ky);
        let outer = RoundRect::new(left, top, width, height, radius);
        let (inset_x, inset_y) = bar
            .border
            .map_or((0.0, 0.0), |b| (b.width * k, b.width * ky));
        let inner = RoundRect::new(
            left + inset_x,
            top + inset_y,
            width - 2.0 * inset_x,
            height - 2.0 * inset_y,
            radius - inset_x.max(inset_y),
        );
        let fill_right = inner.left + inner.width * share;
        let x0 = left.floor().max(0.0) as u32;
        let y0 = top.floor().max(0.0) as u32;
        let x1 = ((left + width).ceil().max(0.0) as u32).min(frame.width());
        let y1 = ((top + height).ceil().max(0.0) as u32).min(frame.height());
        for py in y0..y1 {
            for px in x0..x1 {
                let (cx, cy) = (f64::from(px) + 0.5, f64::from(py) + 0.5);
                let in_outer = outer.coverage(cx, cy);
                if in_outer <= 0.0 {
                    continue;
                }
                let in_inner = inner.coverage(cx, cy);
                let pixel = frame.get_pixel_mut(px, py);
                match bar.fill {
                    BarFill::Gradient(from, to) => {
                        blend(pixel, bar.trail, in_outer);
                        let filled = in_inner * (fill_right - cx + 0.5).clamp(0.0, 1.0);
                        if filled > 0.0 && inner.width > 0.0 {
                            let t = ((cx - inner.left) / inner.width).clamp(0.0, 1.0);
                            blend(pixel, lerp(from, to, t), filled);
                        }
                    }
                    BarFill::Steps(colors) => {
                        // antd's steps bar: cells (width - 20) / 10 wide, 2 px
                        // apart, the first round(10 × share) lit; the box
                        // itself has no trail.
                        let cell = (bar.width - 20.0).max(0.0) / STEPS as f64 * k;
                        let pitch = cell + 2.0 * k;
                        let lit = (share * STEPS as f64).round() as usize;
                        let i = ((cx - inner.left) / pitch).floor();
                        if (0.0..STEPS as f64).contains(&i) {
                            let start = inner.left + i * pitch;
                            let overlap =
                                (start + cell).min(f64::from(px) + 1.0) - start.max(f64::from(px));
                            let i = i as usize;
                            let color = if i < lit { colors[i] } else { bar.trail };
                            blend(pixel, color, in_inner * overlap.clamp(0.0, 1.0));
                        }
                    }
                }
                if let Some(border) = bar.border {
                    blend(pixel, border.color, (in_outer - in_inner).max(0.0));
                }
            }
        }
    }
}

/// A rectangle with rounded corners, for anti-aliased coverage tests.
struct RoundRect {
    left: f64,
    width: f64,
    centre: (f64, f64),
    half: (f64, f64),
    radius: f64,
}

impl RoundRect {
    fn new(left: f64, top: f64, width: f64, height: f64, radius: f64) -> Self {
        let (width, height) = (width.max(0.0), height.max(0.0));
        Self {
            left,
            width,
            centre: (left + width / 2.0, top + height / 2.0),
            half: (width / 2.0, height / 2.0),
            radius: radius.clamp(0.0, width.min(height) / 2.0),
        }
    }

    /// How much of the pixel centred at `(x, y)` lies inside, 0 to 1.
    fn coverage(&self, x: f64, y: f64) -> f64 {
        // Signed distance to a rounded box, negative inside.
        let qx = (x - self.centre.0).abs() - (self.half.0 - self.radius);
        let qy = (y - self.centre.1).abs() - (self.half.1 - self.radius);
        let outside = qx.max(0.0).hypot(qy.max(0.0));
        let distance = outside + qx.max(qy).min(0.0) - self.radius;
        (0.5 - distance).clamp(0.0, 1.0)
    }
}

pub(crate) fn lerp(from: Rgba, to: Rgba, t: f64) -> Rgba {
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
}

/// Paints `color` over `pixel` on `coverage` of its area.
pub(crate) fn blend(pixel: &mut Rgb<u8>, color: Rgba, coverage: f64) {
    let alpha = coverage * f64::from(color.a) / 255.0;
    if alpha <= 0.0 {
        return;
    }
    let mix = |back: u8, front: u8| {
        (f64::from(back) + (f64::from(front) - f64::from(back)) * alpha).round() as u8
    };
    let Rgb([r, g, b]) = *pixel;
    *pixel = Rgb([mix(r, color.r), mix(g, color.g), mix(b, color.b)]);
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
    origin: (f64, f64),
    color: Rgba,
) {
    text_coverage(font, size, text, origin, |px, py, coverage| {
        if px < 0 || py < 0 || px >= i64::from(frame.width()) || py >= i64::from(frame.height()) {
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

/// `text` alone, as coverage in its own line box; `None` when the box is empty.
pub(crate) fn text_image(font: &FontArc, size: f32, text: &str) -> Option<GrayImage> {
    let (width, height) = text_box(font, size, text);
    let (width, height) = (width.ceil() as u32, height.ceil() as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let mut image = GrayImage::new(width, height);
    text_coverage(font, size, text, (0.0, 0.0), |px, py, coverage| {
        if px < 0 || py < 0 || px >= i64::from(width) || py >= i64::from(height) {
            return;
        }
        let pixel = image.get_pixel_mut(px as u32, py as u32);
        // Neighbouring glyphs can overlap: keep the stronger.
        pixel.0[0] = pixel.0[0].max((coverage * 255.0).round() as u8);
    });
    Some(image)
}

/// The text rasteriser: calls `paint` with each pixel `text` touches and the
/// share of it covered, the top-left of the line box being at `(left, top)`.
fn text_coverage(
    font: &FontArc,
    size: f32,
    text: &str,
    (left, top): (f64, f64),
    mut paint: impl FnMut(i64, i64, f32),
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
            paint(
                bounds.min.x as i64 + i64::from(gx),
                bounds.min.y as i64 + i64::from(gy),
                coverage,
            );
        });
    }
}
