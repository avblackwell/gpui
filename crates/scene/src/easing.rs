//! Evaluating easing curves: how an animation's progress follows time.
//!
//! Follows Qt's `QEasingCurve` for the named curves (Robert Penner's equations, with Qt's
//! default amplitude, period and overshoot) and its `bezierCurve` lists for custom curves.

use crate::Easing;

/// The curve families Qt names, each with `In`, `Out`, `InOut` and `OutIn` forms.
pub const FAMILIES: &[&str] = &[
    "Quad", "Cubic", "Quart", "Quint", "Sine", "Expo", "Circ", "Elastic", "Back", "Bounce",
];

/// Every named easing type Qt has that the editor can evaluate, in menu order.
pub fn named_types() -> Vec<String> {
    let mut out = vec!["Linear".to_string()];
    for family in FAMILIES {
        for form in ["In", "Out", "InOut", "OutIn"] {
            out.push(format!("{form}{family}"));
        }
    }
    out
}

fn ease_in(family: &str, t: f64) -> Option<f64> {
    use std::f64::consts::{FRAC_PI_2, PI};
    Some(match family {
        "Quad" => t * t,
        "Cubic" => t * t * t,
        "Quart" => t.powi(4),
        "Quint" => t.powi(5),
        "Sine" => 1. - (t * FRAC_PI_2).cos(),
        "Expo" => {
            if t <= 0. {
                0.
            } else {
                2f64.powf(10. * (t - 1.)) - 0.001
            }
        }
        "Circ" => 1. - (1. - t * t).max(0.).sqrt(),
        "Elastic" => {
            if t <= 0. || t >= 1. {
                return Some(t.clamp(0., 1.));
            }
            let period = 0.3;
            let s = period / 4.;
            let t = t - 1.;
            -(2f64.powf(10. * t) * ((t - s) * 2. * PI / period).sin())
        }
        "Back" => {
            let s = 1.70158;
            t * t * ((s + 1.) * t - s)
        }
        "Bounce" => 1. - out_bounce(1. - t),
        _ => return None,
    })
}

fn out_bounce(t: f64) -> f64 {
    let n = 7.5625;
    if t < 1. / 2.75 {
        n * t * t
    } else if t < 2. / 2.75 {
        let t = t - 1.5 / 2.75;
        n * t * t + 0.75
    } else if t < 2.5 / 2.75 {
        let t = t - 2.25 / 2.75;
        n * t * t + 0.9375
    } else {
        let t = t - 2.625 / 2.75;
        n * t * t + 0.984375
    }
}

/// The progress of a named curve at `t` in `0..=1`, or `None` for a name Qt does not have.
pub fn named_value(name: &str, t: f64) -> Option<f64> {
    let t = t.clamp(0., 1.);
    if name == "Linear" {
        return Some(t);
    }
    let (form, family) = ["InOut", "OutIn", "In", "Out"]
        .iter()
        .find_map(|form| name.strip_prefix(form).map(|family| (*form, family)))?;
    let f = |t: f64| ease_in(family, t);
    let out = |t: f64| f(1. - t).map(|v| 1. - v);
    Some(match form {
        "In" => f(t)?,
        "Out" => out(t)?,
        "InOut" => {
            if t < 0.5 {
                f(2. * t)? / 2.
            } else {
                1. - f(2. - 2. * t)? / 2.
            }
        }
        _ => {
            if t < 0.5 {
                out(2. * t)? / 2.
            } else {
                f(2. * t - 1.)? / 2. + 0.5
            }
        }
    })
}

/// A point on a Qt `bezierCurve` list at `t`: the list holds one or more cubic segments as
/// `c1x, c1y, c2x, c2y, x, y`, starting at `(0, 0)` and ending at `(1, 1)`.
pub fn bezier_value(points: &[f64], t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    let segments: &[[f64; 6]] = points.as_chunks::<6>().0;
    let mut start = (0., 0.);
    for (index, segment) in segments.iter().enumerate() {
        let end = (segment[4], segment[5]);
        if t <= end.0 || index + 1 == segments.len() {
            let c1 = (segment[0], segment[1]);
            let c2 = (segment[2], segment[3]);
            return segment_value(start, c1, c2, end, t);
        }
        start = end;
    }
    t
}

fn cubic(a: f64, b: f64, c: f64, d: f64, s: f64) -> f64 {
    let u = 1. - s;
    u * u * u * a + 3. * u * u * s * b + 3. * u * s * s * c + s * s * s * d
}

/// The curve's y where its x is `x`, found by bisection on the curve parameter, which is
/// robust for the monotonic x the editor allows and close enough for others.
fn segment_value(p0: (f64, f64), c1: (f64, f64), c2: (f64, f64), p1: (f64, f64), x: f64) -> f64 {
    if p1.0 <= p0.0 {
        return p1.1;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.;
        if cubic(p0.0, c1.0, c2.0, p1.0, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cubic(p0.1, c1.1, c2.1, p1.1, (lo + hi) / 2.)
}

impl Easing {
    /// Progress at `t` in `0..=1`. Unknown names fall back to linear, as in Qt.
    pub fn value_at(&self, t: f64) -> f64 {
        match self {
            Easing::Type(name) => named_value(name, t).unwrap_or(t.clamp(0., 1.)),
            Easing::Bezier(points) if points.len() >= 6 => bezier_value(points, t),
            Easing::Bezier(_) => t.clamp(0., 1.),
        }
    }

    /// The curve as a Qt `bezierCurve` list that approximates it closely enough to edit:
    /// a custom curve as it is, and a named curve as one segment fitted to it.
    pub fn to_bezier(&self) -> Vec<f64> {
        match self {
            Easing::Bezier(points) if points.len() >= 6 => points.clone(),
            other => {
                // Fit the control points to the curve at a third and two thirds.
                let a = other.value_at(1. / 3.);
                let b = other.value_at(2. / 3.);
                // With x(s) = s, y(1/3) = a and y(2/3) = b give two linear equations.
                let (a, b) = (a - 1. / 27., b - 8. / 27.);
                let c1y = (3. * a - 1.5 * b).clamp(-1., 2.);
                let c2y = (3. * b - 1.5 * a).clamp(-1., 2.);
                vec![1. / 3., c1y, 2. / 3., c2y, 1., 1.]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_curves_start_and_end_in_place() {
        for name in named_types() {
            let start = named_value(&name, 0.).unwrap();
            let end = named_value(&name, 1.).unwrap();
            assert!(start.abs() < 0.01, "{name} starts at {start}");
            assert!((end - 1.).abs() < 0.01, "{name} ends at {end}");
        }
        assert_eq!(named_value("Wobbly", 0.5), None);
    }

    #[test]
    fn known_values() {
        assert!((named_value("InQuad", 0.5).unwrap() - 0.25).abs() < 1e-9);
        assert!((named_value("OutQuad", 0.5).unwrap() - 0.75).abs() < 1e-9);
        assert!((named_value("InOutQuad", 0.25).unwrap() - 0.125).abs() < 1e-9);
        assert!(named_value("OutBack", 0.7).unwrap() > 1.0, "overshoots");
    }

    #[test]
    fn bezier_curves() {
        let linear = [1. / 3., 1. / 3., 2. / 3., 2. / 3., 1., 1.];
        for t in [0., 0.2, 0.5, 0.9, 1.] {
            assert!((bezier_value(&linear, t) - t).abs() < 1e-6);
        }
        // Two segments: a step up to 0.8 at the middle, then the rest.
        let two = [0.2, 0.8, 0.3, 0.8, 0.5, 0.8, 0.7, 0.8, 0.8, 1., 1., 1.];
        assert!((bezier_value(&two, 0.5) - 0.8).abs() < 1e-6);
        assert!((bezier_value(&two, 1.) - 1.).abs() < 1e-6);
    }

    #[test]
    fn fitted_bezier_matches_the_named_curve() {
        for name in ["InQuad", "OutCubic", "InOutSine"] {
            let easing = Easing::Type(name.into());
            let fitted = Easing::Bezier(easing.to_bezier());
            for t in [1. / 3., 2. / 3.] {
                let diff = (fitted.value_at(t) - easing.value_at(t)).abs();
                assert!(diff < 0.01, "{name} at {t}: {diff}");
            }
        }
    }
}
