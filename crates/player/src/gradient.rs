//! Gradients drawn as pieces GPUI can fill.

use gpui::{div, linear_color_stop, linear_gradient, prelude::*, relative};
use scene::Rgba;

use crate::render::hsla;

/// The color at `t` of stops sorted by position.
pub fn color_at(stops: &[(f64, Rgba)], t: f64) -> Rgba {
    let Some(first) = stops.first() else {
        return Rgba::rgb(0xffffff);
    };
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if t <= b {
            let f = if b > a {
                ((t - a) / (b - a)) as f32
            } else {
                1.
            };
            let mix = |x: f32, y: f32| x + (y - x) * f;
            return Rgba {
                r: mix(ca.r, cb.r),
                g: mix(ca.g, cb.g),
                b: mix(ca.b, cb.b),
                a: mix(ca.a, cb.a),
            };
        }
    }
    stops[stops.len() - 1].1
}

/// The two-color pieces that draw sorted stops from 0 to 1: `(start, end, from, to)`.
pub fn segments(stops: &[(f64, Rgba)]) -> Vec<(f64, f64, Rgba, Rgba)> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Vec::new();
    };
    let mut points = vec![(0., first.1)];
    points.extend(stops.iter().copied());
    points.push((1., last.1));
    points
        .windows(2)
        .filter(|pair| pair[1].0 > pair[0].0)
        .map(|pair| (pair[0].0, pair[1].0, pair[0].1, pair[1].1))
        .collect()
}

/// Draws sorted stops as a horizontal or vertical strip of two-color pieces filling the
/// parent, which must be positioned.
pub fn strip(stops: &[(f64, Rgba)], horizontal: bool) -> Vec<gpui::Div> {
    segments(stops)
        .into_iter()
        .map(|(start, end, from, to)| {
            let piece = div().absolute().bg(linear_gradient(
                if horizontal { 90. } else { 180. },
                linear_color_stop(hsla(from), 0.),
                linear_color_stop(hsla(to), 1.),
            ));
            if horizontal {
                piece
                    .top_0()
                    .bottom_0()
                    .left(relative(start as f32))
                    .w(relative((end - start) as f32))
            } else {
                piece
                    .left_0()
                    .right_0()
                    .top(relative(start as f32))
                    .h(relative((end - start) as f32))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_between_stops_are_mixed() {
        let stops = [(0.2, Rgba::rgb(0x000000)), (0.6, Rgba::rgb(0xffffff))];
        assert_eq!(color_at(&stops, 0.), Rgba::rgb(0x000000));
        assert_eq!(color_at(&stops, 1.), Rgba::rgb(0xffffff));
        let mid = color_at(&stops, 0.4);
        assert!((mid.r - 0.5).abs() < 1e-6 && (mid.g - 0.5).abs() < 1e-6);
    }

    #[test]
    fn segments_cover_the_whole_strip() {
        let stops = [
            (0.25, Rgba::rgb(0xff0000)),
            (0.5, Rgba::rgb(0x00ff00)),
            (0.5, Rgba::rgb(0x0000ff)),
        ];
        let pieces = segments(&stops);
        assert_eq!(pieces.len(), 3);
        assert_eq!((pieces[0].0, pieces[0].1), (0., 0.25));
        assert_eq!((pieces[1].0, pieces[1].1), (0.25, 0.5));
        assert_eq!((pieces[2].0, pieces[2].1), (0.5, 1.));
        assert_eq!(pieces[2].2, Rgba::rgb(0x0000ff));
    }
}
