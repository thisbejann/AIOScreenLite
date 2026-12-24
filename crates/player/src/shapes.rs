//! The `arc` and `block` Items: shapes in a box that may be scaled unevenly
//! and turned. Each pixel is taken back into the box's own units and asked
//! how much of it the shape covers.

use std::f64::consts::TAU;
use std::ops::Range;

use aioscreen_theme::{Arc, ArcFill, Block, BlockFill, Rgba, Widget, STEPS};
use image::{Pixel, Rgb, RgbImage};

use crate::render::{blend, lerp, Bounds};

/// A shape worked out for pictures of one size, ready to lay over any of
/// them: a video changes its Background many times a second and a reading
/// about once.
pub(crate) struct Painted {
    size: (u32, u32),
    spots: Vec<Spot>,
}

/// `color` on `coverage` of the pixel numbered `pixel`, row by row.
struct Spot {
    pixel: u32,
    color: Rgba,
    coverage: f32,
}

impl Painted {
    pub(crate) fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size
    }

    pub(crate) fn lay_over(&self, frame: &mut RgbImage) {
        let levels: &mut [u8] = frame;
        for spot in &self.spots {
            let at = spot.pixel as usize * 3;
            let pixel = Rgb::from_slice_mut(&mut levels[at..at + 3]);
            blend(pixel, spot.color, f64::from(spot.coverage));
        }
    }
}

/// An Item's box on a picture: scaled about its centre, then turned.
struct Placed {
    centre: (f64, f64),
    /// Half the box's size in its own units.
    half: (f64, f64),
    /// Pixels per unit along the box's own sides.
    scale: (f64, f64),
    sin: f64,
    cos: f64,
}

impl Placed {
    /// `ratio` is the picture's pixels per Theme unit.
    fn new(w: &Widget, (width, height): (f64, f64), rotate: f64, ratio: f64) -> Self {
        let half = (width / 2.0, height / 2.0);
        let (sin, cos) = rotate.to_radians().sin_cos();
        Self {
            centre: ((w.x + half.0) * ratio, (w.y + half.1) * ratio),
            half,
            scale: (w.scale * ratio, w.scale_y * ratio),
            sin,
            cos,
        }
    }

    /// The upright box around it.
    fn bounds(&self) -> Bounds {
        let x = (self.half.0 * self.scale.0).abs();
        let y = (self.half.1 * self.scale.1).abs();
        let across = x * self.cos.abs() + y * self.sin.abs();
        let down = x * self.sin.abs() + y * self.cos.abs();
        Bounds {
            left: self.centre.0 - across,
            top: self.centre.1 - down,
            width: 2.0 * across,
            height: 2.0 * down,
        }
    }

    /// Asks `colors` about each pixel the box touches on a picture of `size`.
    /// It gets the pixel's centre in the box's units from the box's centre,
    /// and calls back with each colour there and its coverage, bottom first.
    fn paint(
        &self,
        size: (u32, u32),
        colors: impl Fn(Point, &mut dyn FnMut(Rgba, f64)),
    ) -> Painted {
        let mut spots = Vec::new();
        if self.scale.0 == 0.0 || self.scale.1 == 0.0 {
            return Painted { size, spots };
        }
        let b = self.bounds();
        // `as` holds what is off the picture to its edge.
        let touched = |from: f64, size: f64, end: u32| -> Range<u32> {
            from.floor() as u32..((from + size).ceil() as u32).min(end)
        };
        for py in touched(b.top, b.height, size.1) {
            for px in touched(b.left, b.width, size.0) {
                let dx = f64::from(px) + 0.5 - self.centre.0;
                let dy = f64::from(py) + 0.5 - self.centre.1;
                let at = Point {
                    x: (dx * self.cos + dy * self.sin) / self.scale.0,
                    y: (dy * self.cos - dx * self.sin) / self.scale.1,
                };
                colors(at, &mut |color, coverage| {
                    if coverage > 0.0 && color.a > 0 {
                        spots.push(Spot {
                            pixel: py * size.0 + px,
                            color,
                            coverage: coverage as f32,
                        });
                    }
                });
            }
        }
        Painted { size, spots }
    }

    /// Pixels per unit in a direction of the box, a unit vector.
    fn pixels(&self, (x, y): (f64, f64)) -> f64 {
        1.0 / (x / self.scale.0).hypot(y / self.scale.1)
    }

    /// How much of a pixel is inside an edge `distance` units away (negative
    /// inside), `normal` being the direction straight across the edge.
    fn inside(&self, distance: f64, normal: (f64, f64)) -> f64 {
        (0.5 - distance * self.pixels(normal)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

fn place_arc(w: &Widget, arc: &Arc, ratio: f64) -> Placed {
    Placed::new(w, (arc.width, arc.height), arc.rotate, ratio)
}

fn place_block(w: &Widget, block: &Block, ratio: f64) -> Placed {
    Placed::new(w, (block.width, block.height), block.rotate, ratio)
}

/// The upright box around an arc, in the Theme's own coordinates.
pub(crate) fn arc_bounds(w: &Widget, arc: &Arc) -> Bounds {
    place_arc(w, arc, 1.0).bounds()
}

/// The upright box around a block, in the Theme's own coordinates.
pub(crate) fn block_bounds(w: &Widget, block: &Block) -> Bounds {
    place_block(w, block, 1.0).bounds()
}

/// The middle line of an arc's stroke, in the box's units and in radians.
struct Ring {
    radius: f64,
    thickness: f64,
    /// Where the arc starts, clockwise from the right.
    start: f64,
    /// How far it runs.
    span: f64,
}

/// The part of a ring one colour covers: where it starts along the arc, and
/// how far it runs.
struct Stroke {
    from: f64,
    sweep: f64,
    round: bool,
}

/// A pixel on a ring.
struct Touch {
    at: Point,
    /// How much of it is between the ring's two edges.
    across: f64,
    /// How far along the arc it is, 0 to a whole turn.
    along: f64,
    /// Pixels per radian along the ring here.
    per_radian: f64,
}

impl Ring {
    fn of(arc: &Arc) -> Self {
        let gap = arc.gap.to_radians();
        Self {
            // Above 0, so a disc as thick as it is wide still has angles.
            radius: ((arc.width - arc.thickness) / 2.0).max(1e-6),
            thickness: arc.thickness,
            start: if gap > 0.0 {
                TAU / 4.0 + gap / 2.0
            } else {
                -TAU / 4.0
            },
            span: TAU - gap,
        }
    }

    /// Where the pixel at `at` is on the ring; `None` off it.
    fn touch(&self, placed: &Placed, at: Point) -> Option<Touch> {
        let r = (at.x * at.x + at.y * at.y).sqrt().max(1e-9);
        let out = (at.x / r, at.y / r);
        let across = placed.inside((r - self.radius).abs() - self.thickness / 2.0, out);
        (across > 0.0).then(|| Touch {
            at,
            across,
            along: (at.y.atan2(at.x) - self.start).rem_euclid(TAU),
            per_radian: r * placed.pixels((-out.1, out.0)),
        })
    }

    /// How much of a pixel on the ring the stroke covers.
    fn coverage(&self, placed: &Placed, touch: &Touch, stroke: &Stroke) -> f64 {
        let &Touch {
            at,
            across,
            along,
            per_radian,
        } = touch;
        // Along the ring the pixel is a stretch one pixel long: what it shares
        // with the stroke is exact for thin gaps and leaves a full turn whole.
        let turn = TAU * per_radian;
        let here = (along - stroke.from).rem_euclid(TAU) * per_radian;
        let end = stroke.sweep * per_radian;
        let shared: f64 = [here - turn, here, here + turn]
            .into_iter()
            .map(|here| ((here + 0.5).min(end) - (here - 0.5).max(0.0)).max(0.0))
            .sum();
        let flat = across * shared.min(1.0);
        if !stroke.round {
            return flat;
        }
        [stroke.from, stroke.from + stroke.sweep]
            .into_iter()
            .map(|angle| {
                let (sin, cos) = (self.start + angle).sin_cos();
                let (dx, dy) = (at.x - self.radius * cos, at.y - self.radius * sin);
                let d = dx.hypot(dy).max(1e-9);
                placed.inside(d - self.thickness / 2.0, (dx / d, dy / d))
            })
            .fold(flat, f64::max)
    }

    /// The stroke that covers `share` of the arc. Round ends count towards
    /// its length at the far end and reach out before the start, as the
    /// Vendor App's do; with `share` 0 there is none.
    fn fill(&self, share: f64, round: bool) -> Option<Stroke> {
        let end = if round && share < 1.0 {
            self.thickness / 2.0 / self.radius
        } else {
            0.0
        };
        (share > 0.0).then(|| Stroke {
            from: 0.0,
            sweep: (self.span * share - end).max(0.0),
            round,
        })
    }
}

/// How many pixels long an arc's fill is when full, or its number of steps:
/// a fill that moves by less looks the same.
pub(crate) fn arc_units(w: &Widget, arc: &Arc, ratio: f64) -> f64 {
    match arc.fill {
        ArcFill::Steps(_) => STEPS as f64,
        _ => {
            let ring = Ring::of(arc);
            ring.span * ring.radius * ratio * w.scale.abs().max(w.scale_y.abs())
        }
    }
}

/// Track, then the filled share over it; or the steps, which have no track
/// behind them.
pub(crate) fn paint_arc(
    size: (u32, u32),
    w: &Widget,
    arc: &Arc,
    share: f64,
    ratio: f64,
) -> Painted {
    let placed = place_arc(w, arc, ratio);
    let ring = Ring::of(arc);
    if let ArcFill::Steps(lit) = arc.fill {
        let pitch = ring.span / STEPS as f64;
        // The gap is 2 % of the box's width, measured on the middle line.
        let gap = arc.width * 0.02 / ring.radius;
        let on = (share * STEPS as f64).round() as usize;
        let steps: [Stroke; STEPS] = std::array::from_fn(|i| Stroke {
            from: pitch * i as f64,
            sweep: (pitch - gap).max(0.0),
            round: false,
        });
        return placed.paint(size, |at, put| {
            let Some(touch) = ring.touch(&placed, at) else {
                return;
            };
            for (i, step) in steps.iter().enumerate() {
                let color = if i < on { lit } else { arc.track };
                put(color, ring.coverage(&placed, &touch, step));
            }
        });
    }
    let round = match arc.fill {
        ArcFill::Single { round, .. } => round,
        ArcFill::Across(..) => true,
        ArcFill::Along(..) | ArcFill::Steps(_) => false,
    };
    let track = Stroke {
        from: 0.0,
        sweep: ring.span,
        round,
    };
    let fill = ring.fill(share, round);
    placed.paint(size, |at, put| {
        let Some(touch) = ring.touch(&placed, at) else {
            return;
        };
        put(arc.track, ring.coverage(&placed, &touch, &track));
        let Some(fill) = &fill else { return };
        let color = match arc.fill {
            ArcFill::Single { color, .. } | ArcFill::Steps(color) => color,
            ArcFill::Across(left, right) => {
                let t = (at.x / ring.radius + 1.0) / 2.0;
                lerp(left, right, t.clamp(0.0, 1.0))
            }
            ArcFill::Along(from, to) => lerp(from, to, (touch.along / ring.span).clamp(0.0, 1.0)),
        };
        put(color, ring.coverage(&placed, &touch, fill));
    })
}

/// Fill, then border, both inside the rounded box.
pub(crate) fn paint_block(size: (u32, u32), w: &Widget, block: &Block, ratio: f64) -> Painted {
    let placed = place_block(w, block, ratio);
    let edge = block.border.map_or(0.0, |b| b.width);
    // A gradient spans the box inside the border.
    let inner = (
        (placed.half.0 - edge).max(0.0),
        (placed.half.1 - edge).max(0.0),
    );
    placed.paint(size, |at, put| {
        let outer = box_coverage(&placed, placed.half, block.radius, at);
        if outer <= 0.0 {
            return;
        }
        let mix = |from, to, t: f64| lerp(from, to, t.clamp(0.0, 1.0));
        let color = match block.fill {
            BlockFill::Solid(color) => color,
            BlockFill::Right(from, to) => mix(from, to, (at.x / inner.0 + 1.0) / 2.0),
            BlockFill::Down(from, to) => mix(from, to, (at.y / inner.1 + 1.0) / 2.0),
            BlockFill::Circle(from, to) => mix(from, to, at.x.hypot(at.y) / inner.0.hypot(inner.1)),
        };
        put(color, outer);
        if let Some(border) = block.border {
            let inside = box_coverage(&placed, inner, block.radius - edge, at);
            put(border.color, outer - inside);
        }
    })
}

/// How much of the pixel at `at` a rounded box about the centre covers.
fn box_coverage(placed: &Placed, half: (f64, f64), radius: f64, at: Point) -> f64 {
    let radius = radius.clamp(0.0, half.0.min(half.1));
    let past = (
        at.x.abs() - (half.0 - radius),
        at.y.abs() - (half.1 - radius),
    );
    if radius > 0.0 && past.0 > 0.0 && past.1 > 0.0 {
        let d = past.0.hypot(past.1);
        return placed.inside(d - radius, (past.0 / d, past.1 / d));
    }
    // Along a side, the stretch of the pixel between the two edges: exact
    // for a line thinner than a pixel.
    let side = |at: f64, half: f64, scale: f64| {
        let (at, half) = (at * scale.abs(), half * scale.abs());
        ((at + 0.5).min(half) - (at - 0.5).max(-half)).clamp(0.0, 1.0)
    };
    side(at.x, half.0, placed.scale.0) * side(at.y, half.1, placed.scale.1)
}
