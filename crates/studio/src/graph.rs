//! Drawing helpers for the curve views: lines painted on a canvas element and the bounds
//! of an element captured while it is laid out, so mouse positions map to graph values.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, prelude::*, px, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point};

/// An element filling its parent that records its window bounds during prepaint. When
/// they change, the window draws again, so whatever was placed with the old bounds (such
/// as on the first frame) moves into place.
pub fn capture_bounds(cell: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if cell.get() != bounds {
                cell.set(bounds);
                // A refresh while drawing is ignored, so ask for one on the next frame.
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
        .absolute()
        .size_full()
}

/// Lines through `points`, given relative to the parent's top-left corner, painted on an
/// element filling the parent.
pub fn polyline(points: Vec<Point<Pixels>>, color: Hsla, width: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if points.len() < 2 {
                return;
            }
            let mut path = PathBuilder::stroke(px(width));
            for (index, point) in points.iter().enumerate() {
                let p = bounds.origin + *point;
                if index == 0 {
                    path.move_to(p);
                } else {
                    path.line_to(p);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .size_full()
}

/// A linear map between a value range and a pixel range.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub min: f64,
    pub max: f64,
    /// Pixels at `min` and `max`; `max_px` may be smaller, as for y growing upwards.
    pub min_px: f32,
    pub max_px: f32,
}

impl Axis {
    pub fn to_px(self, value: f64) -> f32 {
        let span = self.max - self.min;
        let t = if span.abs() < 1e-12 {
            0.5
        } else {
            (value - self.min) / span
        };
        self.min_px + (self.max_px - self.min_px) * t as f32
    }

    pub fn to_value(self, px: f32) -> f64 {
        let span = self.max_px - self.min_px;
        let t = if span.abs() < 1e-6 {
            0.
        } else {
            f64::from((px - self.min_px) / span)
        };
        self.min + (self.max - self.min) * t
    }
}

/// A round step for grid lines about `target` values apart.
pub fn nice_step(target: f64) -> f64 {
    if !(target.is_finite() && target > 0.) {
        return 1.;
    }
    let magnitude = 10f64.powf(target.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|m| m * magnitude)
        .find(|step| *step >= target)
        .unwrap_or(10. * magnitude)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_round_trip() {
        let y = Axis {
            min: -10.,
            max: 30.,
            min_px: 200.,
            max_px: 0.,
        };
        assert_eq!(y.to_px(-10.), 200.);
        assert_eq!(y.to_px(30.), 0.);
        assert!((y.to_value(y.to_px(12.5)) - 12.5).abs() < 1e-4);
        assert_eq!(nice_step(7.), 10.);
        assert_eq!(nice_step(0.3), 0.5);
        assert_eq!(nice_step(120.), 200.);
    }
}
