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

/// Lines that moving or resized edges snap to, in scene coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
}

impl Targets {
    /// The parent's edges, its edges inset by the padding and its center, plus each
    /// sibling's edges, center, and edges pushed out by the spacing.
    pub fn new(parent: Rect, siblings: &[Rect]) -> Self {
        let mut targets = Self::default();
        let (padding, spacing) = (padding(), spacing());
        let (l, t) = (parent.origin.x, parent.origin.y);
        let (r, b) = (l + parent.size.x, t + parent.size.y);
        targets
            .xs
            .extend([l, r, (l + r) / 2., l + padding, r - padding]);
        targets
            .ys
            .extend([t, b, (t + b) / 2., t + padding, b - padding]);
        for s in siblings {
            let (l, t) = (s.origin.x, s.origin.y);
            let (r, b) = (l + s.size.x, t + s.size.y);
            targets
                .xs
                .extend([l, r, (l + r) / 2., l - spacing, r + spacing]);
            targets
                .ys
                .extend([t, b, (t + b) / 2., t - spacing, b + spacing]);
        }
        targets
    }
}

/// The nearest line to any of `values` within `threshold`: returns the offset to add to
/// snap, and the line.
pub fn nearest(values: &[f64], lines: &[f64], threshold: f64) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for &v in values {
        for &line in lines {
            let offset = line - v;
            if offset.abs() <= threshold && best.is_none_or(|(o, _)| offset.abs() < o.abs()) {
                best = Some((offset, line));
            }
        }
    }
    best
}

/// Snaps a rectangle being moved: returns the adjusted `(dx, dy)` and the lines snapped to,
/// `(vertical line x, horizontal line y)`.
pub fn snap_move(
    rect: Rect,
    dx: f64,
    dy: f64,
    targets: &Targets,
    threshold: f64,
) -> (f64, f64, Option<f64>, Option<f64>) {
    let l = rect.origin.x + dx;
    let t = rect.origin.y + dy;
    let xs = [l, l + rect.size.x / 2., l + rect.size.x];
    let ys = [t, t + rect.size.y / 2., t + rect.size.y];
    let sx = nearest(&xs, &targets.xs, threshold);
    let sy = nearest(&ys, &targets.ys, threshold);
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
