//! Where a dragged selection snaps: its edges and centre to the canvas's
//! edges and centre and to the other Items', each axis on its own.

use aioscreen_player::Bounds;

/// A line the selection snapped to, in the Theme's own pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    /// A line at `x = at`; otherwise at `y = at`.
    pub vertical: bool,
    pub at: f64,
}

/// The start, middle and end of a span.
fn lines(start: f64, length: f64) -> [f64; 3] {
    [start, start + length / 2.0, start + length]
}

/// How far to shift along one axis so that one of `own` lands on one of
/// `targets`, when that takes no more than `reach`; and that target.
fn nearest(own: [f64; 3], targets: impl Iterator<Item = f64>, reach: f64) -> Option<(f64, f64)> {
    targets
        .flat_map(|target| own.map(|line| (target - line, target)))
        .filter(|(shift, _)| shift.abs() <= reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// The shift that snaps `moving` within `reach`, and the lines it snaps to.
pub fn snap(
    moving: Bounds,
    others: &[Bounds],
    canvas: (f64, f64),
    reach: f64,
) -> ((f64, f64), Vec<Guide>) {
    let across = lines(0.0, canvas.0)
        .into_iter()
        .chain(others.iter().flat_map(|b| lines(b.left, b.width)));
    let down = lines(0.0, canvas.1)
        .into_iter()
        .chain(others.iter().flat_map(|b| lines(b.top, b.height)));
    let x = nearest(lines(moving.left, moving.width), across, reach);
    let y = nearest(lines(moving.top, moving.height), down, reach);
    let guides = [(true, x), (false, y)]
        .into_iter()
        .filter_map(|(vertical, hit)| hit.map(|(_, at)| Guide { vertical, at }))
        .collect();
    ((x.map_or(0.0, |h| h.0), y.map_or(0.0, |h| h.0)), guides)
}
