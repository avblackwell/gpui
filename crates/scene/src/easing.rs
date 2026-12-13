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
        if t < end.0 || index + 1 == segments.len() {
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

/// A step: holds the start value until the very end, as Qt Design Studio's curve editor
/// writes it.
pub const STEP: [f64; 12] = [0., 0., 1., 0., 1., 0., 1., 0., 1., 1., 1., 1.];
/// The spline a linear segment becomes when turned into one: ease in and out.
pub const SPLINE: [f64; 6] = [0.33, 0., 0.67, 1., 1., 1.];

impl Easing {
    pub fn step() -> Self {
        Easing::Bezier(STEP.to_vec())
    }

    pub fn is_step(&self) -> bool {
        matches!(self, Easing::Bezier(points) if points.as_slice() == STEP)
    }

    pub fn is_linear(&self) -> bool {
        matches!(self, Easing::Type(name) if name == "Linear")
    }
}

/// One point of an editable curve, with its incoming and outgoing handles, all in the
/// curve's `0..=1` square (y may overshoot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub pos: (f64, f64),
    pub handle_in: (f64, f64),
    pub handle_out: (f64, f64),
}

/// Which handle of a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    In,
    Out,
}

/// A custom easing curve as points and handles, from `(0, 0)` to `(1, 1)`, for the
/// easing curve editor. Converts to and from Qt's `bezierCurve` list.
#[derive(Clone, Debug, PartialEq)]
pub struct EditableCurve {
    pub points: Vec<CurvePoint>,
}

impl EditableCurve {
    pub fn from_easing(easing: &Easing) -> Self {
        Self::from_bezier(&easing.to_bezier())
    }

    pub fn from_bezier(list: &[f64]) -> Self {
        let segments: &[[f64; 6]] = list.as_chunks::<6>().0;
        let mut points = vec![CurvePoint {
            pos: (0., 0.),
            handle_in: (0., 0.),
            handle_out: (0., 0.),
        }];
        for s in segments {
            points.last_mut().expect("never empty").handle_out = (s[0], s[1]);
            points.push(CurvePoint {
                pos: (s[4], s[5]),
                handle_in: (s[2], s[3]),
                handle_out: (s[4], s[5]),
            });
        }
        if points.len() == 1 {
            return Self::from_bezier(&[1. / 3., 1. / 3., 2. / 3., 2. / 3., 1., 1.]);
        }
        Self { points }
    }

    pub fn to_bezier(&self) -> Vec<f64> {
        self.points
            .windows(2)
            .flat_map(|w| {
                [
                    w[0].handle_out.0,
                    w[0].handle_out.1,
                    w[1].handle_in.0,
                    w[1].handle_in.1,
                    w[1].pos.0,
                    w[1].pos.1,
                ]
            })
            .collect()
    }

    pub fn to_easing(&self) -> Easing {
        Easing::Bezier(self.to_bezier())
    }

    /// Adds a point on the curve at `x`, splitting its segment so the shape is kept.
    /// Returns the new point's index, or `None` at an existing point or outside `0..1`.
    pub fn add_point(&mut self, x: f64) -> Option<usize> {
        if x <= 0. || x >= 1. {
            return None;
        }
        let index = self.points.iter().position(|p| p.pos.0 >= x)?;
        if (self.points[index].pos.0 - x).abs() < 1e-9 {
            return None;
        }
        let (a, b) = (self.points[index - 1], self.points[index]);
        let (p0, p1, p2, p3) = (a.pos, a.handle_out, b.handle_in, b.pos);
        // The curve parameter where x is reached.
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..60 {
            let mid = (lo + hi) / 2.;
            if cubic(p0.0, p1.0, p2.0, p3.0, mid) < x {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let t = (lo + hi) / 2.;
        let lerp = |a: (f64, f64), b: (f64, f64)| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let (q0, q1, q2) = (lerp(p0, p1), lerp(p1, p2), lerp(p2, p3));
        let (r0, r1) = (lerp(q0, q1), lerp(q1, q2));
        let mid = lerp(r0, r1);
        self.points[index - 1].handle_out = q0;
        self.points[index].handle_in = q2;
        self.points.insert(
            index,
            CurvePoint {
                pos: mid,
                handle_in: r0,
                handle_out: r1,
            },
        );
        Some(index)
    }

    /// Removes a point between the ends.
    pub fn remove_point(&mut self, index: usize) -> bool {
        if index == 0 || index + 1 >= self.points.len() {
            return false;
        }
        self.points.remove(index);
        true
    }

    /// Moves a point between the ends, keeping its x between its neighbours' and moving
    /// its handles with it.
    pub fn move_point(&mut self, index: usize, pos: (f64, f64)) {
        if index == 0 || index + 1 >= self.points.len() {
            return;
        }
        let lo = self.points[index - 1].pos.0;
        let hi = self.points[index + 1].pos.0;
        let x = pos.0.clamp(lo, hi);
        let point = &mut self.points[index];
        let (dx, dy) = (x - point.pos.0, pos.1 - point.pos.1);
        point.pos = (x, pos.1);
        point.handle_in = (point.handle_in.0 + dx, point.handle_in.1 + dy);
        point.handle_out = (point.handle_out.0 + dx, point.handle_out.1 + dy);
        self.clamp_handles(index);
    }

    /// Moves a handle, keeping its x inside its segment so the curve stays a function.
    pub fn move_handle(&mut self, index: usize, handle: Handle, pos: (f64, f64)) {
        let Some(point) = self.points.get(index) else {
            return;
        };
        let (lo, hi) = match handle {
            Handle::In if index > 0 => (self.points[index - 1].pos.0, point.pos.0),
            Handle::Out if index + 1 < self.points.len() => {
                (point.pos.0, self.points[index + 1].pos.0)
            }
            _ => return,
        };
        let pos = (pos.0.clamp(lo, hi), pos.1);
        let point = &mut self.points[index];
        match handle {
            Handle::In => point.handle_in = pos,
            Handle::Out => point.handle_out = pos,
        }
    }

    /// Makes a point's handles point in opposite directions, so the curve is smooth there,
    /// keeping each handle's length.
    pub fn unify(&mut self, index: usize) {
        if index == 0 || index + 1 >= self.points.len() {
            return;
        }
        let p = self.points[index];
        let (ix, iy) = (p.pos.0 - p.handle_in.0, p.pos.1 - p.handle_in.1);
        let (ox, oy) = (p.handle_out.0 - p.pos.0, p.handle_out.1 - p.pos.1);
        let (li, lo) = ((ix * ix + iy * iy).sqrt(), (ox * ox + oy * oy).sqrt());
        // The shared direction: the average of both, or whichever exists.
        let (mut dx, mut dy) = (
            ix / li.max(1e-9) + ox / lo.max(1e-9),
            iy / li.max(1e-9) + oy / lo.max(1e-9),
        );
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-9 {
            (dx, dy) = (1., 0.);
        } else {
            (dx, dy) = (dx / len, dy / len);
        }
        self.move_handle(index, Handle::In, (p.pos.0 - dx * li, p.pos.1 - dy * li));
        self.move_handle(index, Handle::Out, (p.pos.0 + dx * lo, p.pos.1 + dy * lo));
    }

    fn clamp_handles(&mut self, index: usize) {
        let p = self.points[index];
        self.move_handle(index, Handle::In, p.handle_in);
        self.move_handle(index, Handle::Out, p.handle_out);
        if index > 0 {
            let q = self.points[index - 1];
            self.move_handle(index - 1, Handle::Out, q.handle_out);
        }
        if index + 1 < self.points.len() {
            let q = self.points[index + 1];
            self.move_handle(index + 1, Handle::In, q.handle_in);
        }
    }
}

/// Reads an easing typed or pasted as text: `Easing.InOutQuad`, `InOutQuad`, or a
/// `bezierCurve` list such as `[0.25, 0.1, 0.25, 1, 1, 1]`.
pub fn parse_easing(text: &str) -> Option<Easing> {
    let text = text.trim().trim_end_matches(';').trim();
    let text = text
        .strip_prefix("easing.bezierCurve:")
        .or_else(|| text.strip_prefix("easing.type:"))
        .unwrap_or(text)
        .trim();
    if text.starts_with('[') {
        let inner = text.strip_prefix('[')?.strip_suffix(']')?;
        let numbers: Vec<f64> = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<f64>().ok().filter(|n| n.is_finite()))
            .collect::<Option<_>>()?;
        if numbers.is_empty() || !numbers.len().is_multiple_of(6) {
            return None;
        }
        let ends = numbers.as_chunks::<6>().0.last()?;
        ((ends[4] - 1.).abs() < 1e-9 && (ends[5] - 1.).abs() < 1e-9)
            .then_some(Easing::Bezier(numbers))
    } else {
        let name = text.strip_prefix("Easing.").unwrap_or(text);
        named_value(name, 0.5).map(|_| Easing::Type(name.to_string()))
    }
}

/// The text [`parse_easing`] reads back.
pub fn format_easing(easing: &Easing) -> String {
    match easing {
        Easing::Type(name) => format!("Easing.{name}"),
        Easing::Bezier(points) => {
            let numbers: Vec<String> = points
                .iter()
                .map(|n| {
                    let text = format!("{:.3}", n);
                    text.trim_end_matches('0').trim_end_matches('.').to_string()
                })
                .map(|t| {
                    if t.is_empty() || t == "-" {
                        "0".into()
                    } else {
                        t
                    }
                })
                .collect();
            format!("[{}]", numbers.join(", "))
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

    #[test]
    fn editable_curves_round_trip_and_split() {
        let list = vec![0.25, 0.1, 0.25, 1., 1., 1.];
        let mut curve = EditableCurve::from_bezier(&list);
        assert_eq!(curve.to_bezier(), list);
        let before = Easing::Bezier(list.clone());
        let index = curve.add_point(0.4).unwrap();
        assert_eq!(index, 1);
        let after = curve.to_easing();
        for t in [0.1, 0.3, 0.4, 0.7, 0.95] {
            assert!((before.value_at(t) - after.value_at(t)).abs() < 1e-6, "{t}");
        }
        curve.move_point(1, (2.0, 0.5));
        assert!(curve.points[1].pos.0 <= 1.);
        assert!(curve.remove_point(1));
        assert!(!curve.remove_point(0));
    }

    #[test]
    fn steps_and_text() {
        let step = Easing::step();
        assert!(step.is_step());
        assert_eq!(step.value_at(0.5), 0.);
        assert_eq!(step.value_at(1.), 1.);
        assert_eq!(
            parse_easing("Easing.OutBack"),
            Some(Easing::Type("OutBack".into()))
        );
        assert_eq!(parse_easing("InQuad"), Some(Easing::Type("InQuad".into())));
        assert_eq!(parse_easing("Wobble"), None);
        let curve = Easing::Bezier(vec![0.25, 0.1, 0.25, 1., 1., 1.]);
        assert_eq!(parse_easing(&format_easing(&curve)), Some(curve));
        assert_eq!(parse_easing("[0.1, 0.2, 0.3]"), None);
        assert_eq!(
            parse_easing("[0.1, 0.2, 0.3, 0.4, 0.9, 0.9]"),
            None,
            "must end at 1, 1"
        );
    }
}
