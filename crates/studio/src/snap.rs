//! Geometry for the canvas tools, kept free of GPUI so it is tested directly: snapping
//! edges and centers to the parent and siblings, resizing from a marker, and rotation
//! angles.

use scene::Rect;

use std::sync::atomic::{AtomicU64, Ordering};

/// Gap kept from the parent's edges and between siblings when snapping: Qt Design
/// Studio's "parent item padding" and "sibling item spacing", 10 unless Preferences
/// change them.
pub const DEFAULT_GAP: f64 = 10.;
static PADDING: AtomicU64 = AtomicU64::new(0x4024_0000_0000_0000); // 10.0
static SPACING: AtomicU64 = AtomicU64::new(0x4024_0000_0000_0000); // 10.0

pub fn padding() -> f64 {
    f64::from_bits(PADDING.load(Ordering::Relaxed))
}

pub fn spacing() -> f64 {
    f64::from_bits(SPACING.load(Ordering::Relaxed))
}

pub fn set_gaps(padding: f64, spacing: f64) {
    PADDING.store(padding.to_bits(), Ordering::Relaxed);
    SPACING.store(spacing.to_bits(), Ordering::Relaxed);
}
/// How close, in screen pixels, an edge must come to a line to snap to it.
pub const THRESHOLD_PX: f64 = 6.;

/// What a snap line belongs to: the parent (`sibling: None`) or the sibling at that index
/// in the list given to [`Targets::new`], and which of its lines it comes from: 0 for the
/// left or top edge, 1 for the center, 2 for the right or bottom edge. Padding and
/// spacing lines belong to the edge they are measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub sibling: Option<usize>,
    pub line: u8,
}

/// Lines that moving or resized edges snap to, in scene coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    /// What each line in `xs` and `ys` belongs to.
    pub x_sources: Vec<Source>,
    pub y_sources: Vec<Source>,
}

impl Targets {
    /// The parent's edges, its edges inset by the padding and its center, plus each
    /// sibling's edges, center, and edges pushed out by the spacing.
    pub fn new(parent: Rect, siblings: &[Rect]) -> Self {
        let mut targets = Self::default();
        let (padding, spacing) = (padding(), spacing());
        let lines = [0, 2, 1, 0, 2];
        let mut add = |r: &Rect, sibling: Option<usize>, gap: f64| {
            let (l, t) = (r.origin.x, r.origin.y);
            let (rr, b) = (l + r.size.x, t + r.size.y);
            targets.xs.extend([l, rr, (l + rr) / 2., l + gap, rr - gap]);
            targets.ys.extend([t, b, (t + b) / 2., t + gap, b - gap]);
            for line in lines {
                targets.x_sources.push(Source { sibling, line });
                targets.y_sources.push(Source { sibling, line });
            }
        };
        add(&parent, None, padding);
        for (i, s) in siblings.iter().enumerate() {
            // Outside a sibling: the gap is pushed out from its edges.
            add(s, Some(i), -spacing);
        }
        targets
    }
}

/// The nearest line to any of `values` within `threshold`: returns the offset to add to
/// snap, and the line.
pub fn nearest(values: &[f64], lines: &[f64], threshold: f64) -> Option<(f64, f64)> {
    nearest_hit(values, lines, threshold).map(|(offset, line, _, _)| (offset, line))
}

/// Like [`nearest`], also giving which value and which line met.
fn nearest_hit(values: &[f64], lines: &[f64], threshold: f64) -> Option<(f64, f64, usize, usize)> {
    let mut best: Option<(f64, f64, usize, usize)> = None;
    for (vi, &v) in values.iter().enumerate() {
        for (li, &line) in lines.iter().enumerate() {
            let offset = line - v;
            if offset.abs() <= threshold && best.is_none_or(|(o, ..)| offset.abs() < o.abs()) {
                best = Some((offset, line, vi, li));
            }
        }
    }
    best
}

/// A snap made while moving: the line, the moving item's edge that met it (0 start,
/// 1 center, 2 end) and what the line belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub line: f64,
    pub edge: u8,
    pub source: Source,
}

/// Snaps a rectangle being moved: returns the adjusted `(dx, dy)` and the lines snapped to,
/// `(vertical line x, horizontal line y)`.
#[cfg(test)]
pub fn snap_move(
    rect: Rect,
    dx: f64,
    dy: f64,
    targets: &Targets,
    threshold: f64,
) -> (f64, f64, Option<f64>, Option<f64>) {
    let (dx, dy, hx, hy) = snap_move_hits(rect, dx, dy, targets, threshold);
    (dx, dy, hx.map(|h| h.line), hy.map(|h| h.line))
}

/// [`snap_move`] with what each axis snapped to.
pub fn snap_move_hits(
    rect: Rect,
    dx: f64,
    dy: f64,
    targets: &Targets,
    threshold: f64,
) -> (f64, f64, Option<Hit>, Option<Hit>) {
    let l = rect.origin.x + dx;
    let t = rect.origin.y + dy;
    let xs = [l, l + rect.size.x / 2., l + rect.size.x];
    let ys = [t, t + rect.size.y / 2., t + rect.size.y];
    let hit = |found: Option<(f64, f64, usize, usize)>, sources: &[Source]| {
        found.and_then(|(offset, line, vi, li)| {
            let source = *sources.get(li)?;
            Some((
                offset,
                Hit {
                    line,
                    edge: vi as u8,
                    source,
                },
            ))
        })
    };
    let sx = hit(nearest_hit(&xs, &targets.xs, threshold), &targets.x_sources);
    let sy = hit(nearest_hit(&ys, &targets.ys, threshold), &targets.y_sources);
    (
        dx + sx.map_or(0., |s| s.0),
        dy + sy.map_or(0., |s| s.0),
        sx.map(|s| s.1),
        sy.map(|s| s.1),
    )
}

/// Which marker is dragged: -1, 0 or 1 on each axis (left, middle, right; top, middle,
/// bottom).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    pub x: i8,
    pub y: i8,
}

impl Handle {
    pub const ALL: [Handle; 8] = [
        Handle { x: -1, y: -1 },
        Handle { x: 0, y: -1 },
        Handle { x: 1, y: -1 },
        Handle { x: 1, y: 0 },
        Handle { x: 1, y: 1 },
        Handle { x: 0, y: 1 },
        Handle { x: -1, y: 1 },
        Handle { x: -1, y: 0 },
    ];

    pub fn is_corner(self) -> bool {
        self.x != 0 && self.y != 0
    }
}

/// Options held while resizing.
#[derive(Clone, Copy, Debug, Default)]
pub struct ResizeMode {
    /// Alt: resize around the center.
    pub from_center: bool,
    /// Shift: keep the aspect ratio.
    pub keep_aspect: bool,
}

/// The rectangle after dragging `handle` by `(dx, dy)`. `snap` is offered each moved edge's
/// new coordinate (`true` for x) and returns a snapped one. Sizes stay at least 1.
pub fn resize(
    start: Rect,
    handle: Handle,
    dx: f64,
    dy: f64,
    mode: ResizeMode,
    mut snap: impl FnMut(bool, f64) -> f64,
) -> Rect {
    // One axis: the new length, from the start position and length, which side moves
    // and the drag along it.
    let length = |pos: f64, len: f64, side: i8, d: f64, snap: &mut dyn FnMut(f64) -> f64| {
        let k = if mode.from_center { 2. } else { 1. };
        match side {
            1 => len + k * (snap(pos + len + d) - (pos + len)),
            -1 => len - k * (snap(pos + d) - pos),
            _ => len,
        }
    };
    let mut w = length(start.origin.x, start.size.x, handle.x, dx, &mut |v| {
        snap(true, v)
    })
    .max(1.);
    let mut h = length(start.origin.y, start.size.y, handle.y, dy, &mut |v| {
        snap(false, v)
    })
    .max(1.);
    if mode.keep_aspect && start.size.x > 0. && start.size.y > 0. {
        let ratio = start.size.x / start.size.y;
        let by_width = match (handle.x, handle.y) {
            (0, _) => false,
            (_, 0) => true,
            _ => (w / start.size.x - 1.).abs() >= (h / start.size.y - 1.).abs(),
        };
        if by_width {
            h = w / ratio;
        } else {
            w = h * ratio;
        }
    }
    // Keep the opposite side, or the center, where it was.
    let place = |start_pos: f64, start_len: f64, len: f64, side: i8| match side {
        _ if mode.from_center || (side == 0 && len != start_len) => {
            start_pos + (start_len - len) / 2.
        }
        -1 => start_pos + start_len - len,
        _ => start_pos,
    };
    let x = place(start.origin.x, start.size.x, w, handle.x);
    let y = place(start.origin.y, start.size.y, h, handle.y);
    Rect {
        origin: scene::Vec2 { x, y },
        size: scene::Vec2 { x: w, y: h },
    }
}

/// The rotation after turning from `start_angle` to `angle` (degrees, from the item's
/// center), starting at `start_rotation`. Shift snaps to 5°, Alt to 45°.
pub fn rotation(start_rotation: f64, start_angle: f64, angle: f64, shift: bool, alt: bool) -> f64 {
    let mut r = start_rotation + (angle - start_angle);
    r = (r + 180.).rem_euclid(360.) - 180.;
    let step = if alt {
        45.
    } else if shift {
        5.
    } else {
        0.1
    };
    let r = (r / step).round() * step;
    // Tidy floating noise such as 12.300000000001.
    (r * 10.).round() / 10.
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::Vec2;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect {
            origin: Vec2 { x, y },
            size: Vec2 { x: w, y: h },
        }
    }

    #[test]
    fn moves_snap_to_parent_and_siblings() {
        let targets = Targets::new(rect(0., 0., 400., 300.), &[rect(100., 100., 50., 50.)]);
        // Left edge 3 px from the parent's padding line at 10.
        let (dx, dy, gx, gy) = snap_move(rect(20., 50., 40., 40.), -13., 0., &targets, 6.);
        assert_eq!((dx, gx), (-10., Some(10.)));
        // y: top 50 → 50, nothing within 6 (lines at 0, 10, 90, 100, 140...), bottom 90 → 90.
        assert_eq!((dy, gy), (0., Some(90.)));
        // The center lines up with the parent's center.
        let (dx, _, gx, _) = snap_move(rect(0., 0., 40., 40.), 178., 0., &targets, 6.);
        assert_eq!((dx, gx), (180., Some(200.)));
        // Too far from everything: unchanged.
        let (dx, _, gx, _) = snap_move(rect(0., 0., 4., 4.), 60., 0., &targets, 2.);
        assert_eq!((dx, gx), (60., None));
    }

    #[test]
    fn snaps_say_which_edge_met_which_line() {
        let targets = Targets::new(rect(0., 0., 400., 300.), &[rect(100., 100., 50., 50.)]);
        // The padding line at 10 belongs to the parent's left edge.
        let (_, _, hx, _) = snap_move_hits(rect(20., 50., 40., 40.), -13., 0., &targets, 6.);
        let hx = hx.unwrap();
        assert_eq!(
            (hx.edge, hx.source),
            (
                0,
                Source {
                    sibling: None,
                    line: 0
                }
            )
        );
        // A right edge 10 short of the sibling's left edge meets its spacing line.
        let (_, _, hx, _) = snap_move_hits(rect(0., 0., 40., 40.), 52., 0., &targets, 6.);
        let hx = hx.unwrap();
        assert_eq!(hx.line, 90.);
        assert_eq!(
            (hx.edge, hx.source),
            (
                2,
                Source {
                    sibling: Some(0),
                    line: 0
                }
            )
        );
    }

    #[test]
    fn resizes_from_markers() {
        let start = rect(10., 10., 100., 50.);
        let none = |_: bool, v: f64| v;
        let plain = ResizeMode::default();
        assert_eq!(
            resize(start, Handle { x: 1, y: 1 }, 20., 10., plain, none),
            rect(10., 10., 120., 60.)
        );
        assert_eq!(
            resize(start, Handle { x: -1, y: 0 }, 20., 99., plain, none),
            rect(30., 10., 80., 50.)
        );
        // Alt: around the center.
        let center = ResizeMode {
            from_center: true,
            ..plain
        };
        assert_eq!(
            resize(start, Handle { x: 1, y: 0 }, 10., 0., center, none),
            rect(0., 10., 120., 50.)
        );
        // Shift: keeps 2:1, following the larger change, anchored at the far corner.
        let aspect = ResizeMode {
            keep_aspect: true,
            ..plain
        };
        assert_eq!(
            resize(start, Handle { x: -1, y: -1 }, -100., 0., aspect, none),
            rect(-90., -40., 200., 100.)
        );
        // An edge marker with Shift scales the other axis around its center.
        assert_eq!(
            resize(start, Handle { x: 0, y: 1 }, 0., 50., aspect, none),
            rect(-40., 10., 200., 100.)
        );
        // Snapping the moved edge.
        let snapped = resize(start, Handle { x: 1, y: 0 }, 37., 0., plain, |x, v| {
            if x {
                150.
            } else {
                v
            }
        });
        assert_eq!(snapped, rect(10., 10., 140., 50.));
        // Never below 1.
        let tiny = resize(start, Handle { x: 1, y: 0 }, -500., 0., plain, none);
        assert_eq!(tiny.size.x, 1.);
    }

    #[test]
    fn rotation_snaps() {
        assert_eq!(rotation(0., 10., 42.34, false, false), 32.3);
        assert_eq!(rotation(0., 0., 32., true, false), 30.);
        assert_eq!(rotation(0., 0., 30., false, true), 45.);
        assert_eq!(rotation(170., 0., 20., false, false), -170.);
    }
}
