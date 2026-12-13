//! A `PathView`'s `path: Path { ... }`: where its delegates sit. Paths of lines and
//! quadratic and cubic curves with literal coordinates are read into the model, so the
//! canvas can lay delegates along them and their points can be dragged in the 2D view.
//! Other paths stay as text, and the canvas places delegates on an ellipse instead.

/// One piece of a path, ending at `(x, y)`.
#[derive(Clone, Debug, PartialEq)]
pub enum PathSegment {
    Line {
        x: f64,
        y: f64,
    },
    Quad {
        x: f64,
        y: f64,
        control_x: f64,
        control_y: f64,
    },
    Cubic {
        x: f64,
        y: f64,
        control1_x: f64,
        control1_y: f64,
        control2_x: f64,
        control2_y: f64,
    },
}

impl PathSegment {
    pub fn end(&self) -> (f64, f64) {
        match *self {
            PathSegment::Line { x, y }
            | PathSegment::Quad { x, y, .. }
            | PathSegment::Cubic { x, y, .. } => (x, y),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            PathSegment::Line { .. } => "PathLine",
            PathSegment::Quad { .. } => "PathQuad",
            PathSegment::Cubic { .. } => "PathCubic",
        }
    }

    /// The segment's points: its end, then its control points.
    fn points_mut(&mut self) -> Vec<(&mut f64, &mut f64)> {
        match self {
            PathSegment::Line { x, y } => vec![(x, y)],
            PathSegment::Quad {
                x,
                y,
                control_x,
                control_y,
            } => vec![(x, y), (control_x, control_y)],
            PathSegment::Cubic {
                x,
                y,
                control1_x,
                control1_y,
                control2_x,
                control2_y,
            } => vec![(x, y), (control1_x, control1_y), (control2_x, control2_y)],
        }
    }

    /// The properties as written, in order.
    fn props(&self) -> Vec<(&'static str, f64)> {
        match *self {
            PathSegment::Line { x, y } => vec![("x", x), ("y", y)],
            PathSegment::Quad {
                x,
                y,
                control_x,
                control_y,
            } => vec![
                ("x", x),
                ("y", y),
                ("controlX", control_x),
                ("controlY", control_y),
            ],
            PathSegment::Cubic {
                x,
                y,
                control1_x,
                control1_y,
                control2_x,
                control2_y,
            } => vec![
                ("x", x),
                ("y", y),
                ("control1X", control1_x),
                ("control1Y", control1_y),
                ("control2X", control2_x),
                ("control2Y", control2_y),
            ],
        }
    }
}

/// What a handle on the path is: the start, a segment's end, or a control point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    Point,
    Control,
}

/// A `Path`: a start and segments, in the view's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewPath {
    pub start_x: f64,
    pub start_y: f64,
    pub segments: Vec<PathSegment>,
}

impl ViewPath {
    /// The path as a polyline, each curve cut into `steps` pieces.
    pub fn polyline(&self, steps: usize) -> Vec<(f64, f64)> {
        let mut out = vec![(self.start_x, self.start_y)];
        let mut from = (self.start_x, self.start_y);
        for segment in &self.segments {
            match *segment {
                PathSegment::Line { x, y } => out.push((x, y)),
                PathSegment::Quad {
                    x,
                    y,
                    control_x,
                    control_y,
                } => {
                    for i in 1..=steps {
                        let t = i as f64 / steps as f64;
                        let u = 1. - t;
                        out.push((
                            u * u * from.0 + 2. * u * t * control_x + t * t * x,
                            u * u * from.1 + 2. * u * t * control_y + t * t * y,
                        ));
                    }
                }
                PathSegment::Cubic {
                    x,
                    y,
                    control1_x,
                    control1_y,
                    control2_x,
                    control2_y,
                } => {
                    for i in 1..=steps {
                        let t = i as f64 / steps as f64;
                        let u = 1. - t;
                        let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
                        out.push((
                            a * from.0 + b * control1_x + c * control2_x + d * x,
                            a * from.1 + b * control1_y + c * control2_y + d * y,
                        ));
                    }
                }
            }
            from = segment.end();
        }
        out
    }

    /// Whether the path ends where it starts.
    pub fn closed(&self) -> bool {
        self.segments.last().is_some_and(|s| {
            let (x, y) = s.end();
            (x - self.start_x).abs() < 1e-9 && (y - self.start_y).abs() < 1e-9
        })
    }

    /// The point on segment `index` (starting at `from`) at curve parameter `t`.
    fn segment_point(segment: &PathSegment, from: (f64, f64), t: f64) -> (f64, f64) {
        let u = 1. - t;
        match *segment {
            PathSegment::Line { x, y } => (from.0 + (x - from.0) * t, from.1 + (y - from.1) * t),
            PathSegment::Quad {
                x,
                y,
                control_x,
                control_y,
            } => (
                u * u * from.0 + 2. * u * t * control_x + t * t * x,
                u * u * from.1 + 2. * u * t * control_y + t * t * y,
            ),
            PathSegment::Cubic {
                x,
                y,
                control1_x,
                control1_y,
                control2_x,
                control2_y,
            } => {
                let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
                (
                    a * from.0 + b * control1_x + c * control2_x + d * x,
                    a * from.1 + b * control1_y + c * control2_y + d * y,
                )
            }
        }
    }

    /// The point a fraction `t` (0 to 1) of the way along the path, as Qt's PathView
    /// measures it: segments share the path by their lengths, and within a segment the
    /// fraction is the curve's own parameter.
    pub fn point_at(&self, t: f64) -> (f64, f64) {
        let mut from = (self.start_x, self.start_y);
        let mut pieces = Vec::new();
        for segment in &self.segments {
            let one = ViewPath {
                start_x: from.0,
                start_y: from.1,
                segments: vec![segment.clone()],
            };
            let length: f64 = one
                .polyline(64)
                .windows(2)
                .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
                .sum();
            pieces.push((segment, from, length));
            from = segment.end();
        }
        let total: f64 = pieces.iter().map(|p| p.2).sum();
        if total <= 0. {
            return (self.start_x, self.start_y);
        }
        let mut left = t.clamp(0., 1.) * total;
        for (i, (segment, from, length)) in pieces.iter().enumerate() {
            if left <= *length || i == pieces.len() - 1 {
                let local = if *length > 0. {
                    (left / length).min(1.)
                } else {
                    0.
                };
                return Self::segment_point(segment, *from, local);
            }
            left -= length;
        }
        (self.start_x, self.start_y)
    }

    /// Where `count` delegates sit, as Qt's PathView spreads them: evenly along the
    /// path (see [`point_at`](Self::point_at)), the first at the start.
    pub fn item_positions(&self, count: usize) -> Vec<(f64, f64)> {
        (0..count)
            .map(|i| self.point_at(i as f64 / count.max(1) as f64))
            .collect()
    }

    /// Every draggable point, in order: the start, then each segment's end and controls.
    pub fn handles(&self) -> Vec<((f64, f64), HandleKind)> {
        let mut out = vec![((self.start_x, self.start_y), HandleKind::Point)];
        for segment in &self.segments {
            let mut copy = segment.clone();
            for (i, (x, y)) in copy.points_mut().into_iter().enumerate() {
                let kind = if i == 0 {
                    HandleKind::Point
                } else {
                    HandleKind::Control
                };
                out.push(((*x, *y), kind));
            }
        }
        out
    }

    /// The path with handle `index` (as [`handles`](Self::handles) numbers them) at `to`.
    pub fn with_handle(&self, index: usize, to: (f64, f64)) -> ViewPath {
        let mut path = self.clone();
        if index == 0 {
            path.start_x = to.0;
            path.start_y = to.1;
            return path;
        }
        let mut n = 1;
        for segment in &mut path.segments {
            for (x, y) in segment.points_mut() {
                if n == index {
                    *x = to.0;
                    *y = to.1;
                    return path;
                }
                n += 1;
            }
        }
        path
    }

    /// The path as QML, `path: Path { ... }`, its continuation lines at `depth`.
    pub fn to_qml(&self, depth: usize) -> String {
        let pad = |depth: usize| crate::qml::INDENT.repeat(depth);
        let num = crate::qml::format_number;
        let mut out = format!(
            "path: Path {{\n{}startX: {}\n{}startY: {}\n",
            pad(depth + 1),
            num(self.start_x),
            pad(depth + 1),
            num(self.start_y)
        );
        for segment in &self.segments {
            let props: Vec<String> = segment
                .props()
                .into_iter()
                .map(|(name, value)| format!("{name}: {}", num(value)))
                .collect();
            out.push_str(&format!(
                "{}{} {{ {} }}\n",
                pad(depth + 1),
                segment.type_name(),
                props.join("; ")
            ));
        }
        out.push_str(&pad(depth));
        out.push('}');
        out
    }
}
