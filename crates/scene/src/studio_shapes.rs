//! Qt Quick Studio Components shapes, from `QtQuick.Studio.Components`: Rectangle (with
//! per-corner radii and bevels), Border, Ellipse, Triangle, Arc and Pie, drawn from a
//! fill colour or gradient and a stroke with a style, join and cap; and Flipable, which
//! shows its first child or, turned past 90 degrees, its second.
//!
//! The outlines are worked out here as polygons in the item's own coordinates, so the
//! editor only has to fill and stroke them.

use crate::types::{PropSpec, TypeInfo};
use crate::value::{PropKind, PropValue, Rgba};

pub const MODULE: &str = "QtQuick.Studio.Components";

/// The shape types, in library order, with the label the library shows.
pub const TYPES: &[(&str, &str)] = &[
    ("ArcItem", "Arc"),
    ("BorderItem", "Border"),
    ("EllipseItem", "Ellipse"),
    ("FlipableItem", "Flipable"),
    ("GroupItem", "Group"),
    ("PieItem", "Pie"),
    ("RectangleItem", "Rectangle"),
    ("TriangleItem", "Triangle"),
];

pub const STROKE_STYLES: &[&str] = &["ShapePath.SolidLine", "ShapePath.DashLine"];
pub const JOIN_STYLES: &[&str] = &[
    "ShapePath.MiterJoin",
    "ShapePath.BevelJoin",
    "ShapePath.RoundJoin",
];
pub const CAP_STYLES: &[&str] = &[
    "ShapePath.FlatCap",
    "ShapePath.SquareCap",
    "ShapePath.RoundCap",
];

pub fn is_shape(type_name: &str) -> bool {
    TYPES
        .iter()
        .any(|(name, _)| *name == type_name && !matches!(*name, "FlipableItem" | "GroupItem"))
}

/// What a new instance of each type starts with, as Qt Design Studio's library does.
pub fn initial(type_name: &str) -> Vec<(&'static str, PropValue)> {
    use PropValue as V;
    let size = |w: f64, h: f64| vec![("width", V::Number(w)), ("height", V::Number(h))];
    match type_name {
        "ArcItem" | "PieItem" | "EllipseItem" => size(150., 150.),
        "FlipableItem" => size(200., 200.),
        "GroupItem" => vec![],
        "TriangleItem" => size(150., 120.),
        _ => size(200., 150.),
    }
}

/// The shape types' descriptions. `ty` adds Item's properties to a type's own.
pub(crate) fn types(
    ty: impl Fn(&'static str, bool, &'static str, Vec<PropSpec>) -> TypeInfo,
) -> Vec<TypeInfo> {
    use PropKind as K;
    use PropValue as V;
    let p = |group: &'static str,
             name: &'static str,
             label: &'static str,
             kind: PropKind,
             default: PropValue| PropSpec {
        name,
        label,
        group,
        kind,
        default,
    };
    let num = |group, name, label, d: f64| p(group, name, label, K::Number, V::Number(d));
    let flag = |group, name, label, d: bool| p(group, name, label, K::Bool, V::Bool(d));
    let color = |group, name, label, c: Rgba| p(group, name, label, K::Color, V::Color(c));
    let choice = |group, name, label, names: &'static [&'static str]| {
        p(group, name, label, K::Enum(names), V::Enum(names[0].into()))
    };
    let white = Rgba::rgb(0xffffff);
    let red = Rgba::rgb(0xff0000);
    let stroke = |with_fill: bool| {
        let mut out = vec![];
        if with_fill {
            out.push(color("Fill", "fillColor", "Fill color", white));
        }
        out.extend([
            color("Stroke", "strokeColor", "Stroke color", red),
            num("Stroke", "strokeWidth", "Stroke width", 4.),
            choice("Stroke", "strokeStyle", "Stroke style", STROKE_STYLES),
            choice("Stroke", "joinStyle", "Join style", JOIN_STYLES),
        ]);
        out
    };
    let corners = |group: &'static str| {
        let mut out = vec![num(group, "radius", "Radius", 10.)];
        for (name, label) in [
            ("topLeftRadius", "Top left"),
            ("topRightRadius", "Top right"),
            ("bottomRightRadius", "Bottom right"),
            ("bottomLeftRadius", "Bottom left"),
        ] {
            out.push(num(group, name, label, 10.));
        }
        out.push(flag("Bevels", "bevel", "All corners", false));
        for (name, label) in [
            ("topLeftBevel", "Top left"),
            ("topRightBevel", "Top right"),
            ("bottomRightBevel", "Bottom right"),
            ("bottomLeftBevel", "Bottom left"),
        ] {
            out.push(flag("Bevels", name, label, false));
        }
        out
    };
    let with = |mut a: Vec<PropSpec>, b: Vec<PropSpec>| {
        a.extend(b);
        a
    };
    let angles = || {
        vec![
            num("Angles", "begin", "Begin", 0.),
            num("Angles", "end", "End", 90.),
        ]
    };
    vec![
        ty(
            MODULE,
            true,
            "RectangleItem",
            with(stroke(true), corners("Corners")),
        ),
        ty(MODULE, true, "BorderItem", {
            let mut props = with(stroke(false), corners("Corners"));
            for (name, label) in [
                ("drawTop", "Draw top"),
                ("drawRight", "Draw right"),
                ("drawBottom", "Draw bottom"),
                ("drawLeft", "Draw left"),
            ] {
                props.push(flag("Sides", name, label, true));
            }
            props
        }),
        ty(MODULE, true, "EllipseItem", stroke(true)),
        ty(
            MODULE,
            true,
            "TriangleItem",
            with(
                stroke(true),
                vec![
                    num("Margins", "topMargin", "Top", 0.),
                    num("Margins", "rightMargin", "Right", 0.),
                    num("Margins", "bottomMargin", "Bottom", 0.),
                    num("Margins", "leftMargin", "Left", 0.),
                ],
            ),
        ),
        ty(MODULE, false, "ArcItem", {
            let mut props = vec![color(
                "Fill",
                "fillColor",
                "Fill color",
                Rgba {
                    r: 0.,
                    g: 0.,
                    b: 0.,
                    a: 0.,
                },
            )];
            props.extend(stroke(false));
            props.extend(angles());
            props.extend([
                num("Arc", "arcWidth", "Arc width", 10.),
                flag("Arc", "outlineArc", "Outline arc", false),
                flag("Arc", "round", "Round ends", false),
                choice("Arc", "capStyle", "Cap style", CAP_STYLES),
            ]);
            props
        }),
        ty(MODULE, false, "PieItem", with(stroke(true), angles())),
        // A Group is as big as its children reach.
        ty(MODULE, true, "GroupItem", vec![]),
        ty(MODULE, true, "FlipableItem", {
            vec![
                num("Flipable", "flipAngle", "Flip angle", 0.),
                num("Flipable", "opacityFront", "Front opacity", 1.),
                num("Flipable", "opacityBack", "Back opacity", 1.),
            ]
        }),
    ]
}

/// A point in an item's own coordinates.
pub type Pt = (f64, f64);

/// One run of a shape's outline. A closed contour returns to its first point.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub points: Vec<Pt>,
    pub closed: bool,
}

/// A shape's outlines: what is filled, and what is stroked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// Filled with the fill colour or gradient, even-odd.
    pub fill: Vec<Contour>,
    /// Stroked with the stroke colour, width and style, centred on the line.
    pub stroke: Vec<Contour>,
}

/// The four corners, clockwise from the top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners {
    pub radius: [f64; 4],
    pub bevel: [bool; 4],
}

/// Points along an elliptical arc around `c` with radii `r`, from `a0` to `a1` degrees
/// clockwise from 12 o'clock. `a1` may be below `a0` to go the other way.
pub fn arc_points(c: Pt, r: Pt, a0: f64, a1: f64) -> Vec<Pt> {
    let sweep = a1 - a0;
    let steps = ((sweep.abs() / 6.).ceil() as usize).max(1);
    (0..=steps)
        .map(|i| {
            let a = (a0 + sweep * i as f64 / steps as f64).to_radians();
            (c.0 + r.0 * a.sin(), c.1 - r.1 * a.cos())
        })
        .collect()
}

/// A rounded or bevelled rectangle `inset` in from the item's edges, clockwise from the
/// top left. Radii are cut down to fit.
pub fn rect_points(w: f64, h: f64, corners: Corners, inset: f64) -> Vec<Pt> {
    let (l, t, r, b) = (inset, inset, w - inset, h - inset);
    let max = ((r - l).min(b - t) / 2.).max(0.);
    let rad = corners.radius.map(|v| (v - inset).clamp(0., max));
    let mut out = Vec::new();
    // Corner centres and the angle each corner's arc starts at.
    let spec = [
        ((l, t), (l + rad[0], t + rad[0]), 270.),
        ((r, t), (r - rad[1], t + rad[1]), 0.),
        ((r, b), (r - rad[2], b - rad[2]), 90.),
        ((l, b), (l + rad[3], b - rad[3]), 180.),
    ];
    for (i, (corner, centre, start)) in spec.into_iter().enumerate() {
        let radius = rad[i];
        if radius <= 0. {
            out.push(corner);
        } else if corners.bevel[i] {
            let pts = arc_points(centre, (radius, radius), start, start + 90.);
            out.push(pts[0]);
            out.push(*pts.last().unwrap());
        } else {
            out.extend(arc_points(centre, (radius, radius), start, start + 90.));
        }
    }
    out
}

/// The sides of a border, as runs: the whole outline when all four are drawn, else each
/// drawn side on its own, corner to corner.
pub fn border_contours(
    w: f64,
    h: f64,
    corners: Corners,
    inset: f64,
    sides: [bool; 4],
) -> Vec<Contour> {
    if sides.iter().all(|s| *s) {
        return vec![Contour {
            points: rect_points(w, h, corners, inset),
            closed: true,
        }];
    }
    let (l, t, r, b) = (inset, inset, w - inset, h - inset);
    let lines = [
        [(l, t), (r, t)],
        [(r, t), (r, b)],
        [(r, b), (l, b)],
        [(l, b), (l, t)],
    ];
    lines
        .into_iter()
        .zip(sides)
        .filter(|(_, on)| *on)
        .map(|(line, _)| Contour {
            points: line.to_vec(),
            closed: false,
        })
        .collect()
}

pub fn ellipse_points(w: f64, h: f64, inset: f64) -> Vec<Pt> {
    let mut pts = arc_points(
        (w / 2., h / 2.),
        ((w / 2. - inset).max(0.), (h / 2. - inset).max(0.)),
        0.,
        360.,
    );
    pts.pop();
    pts
}

/// A triangle pointing up: top centre, bottom right, bottom left, inside the margins.
/// `margins` are top, right, bottom and left.
pub fn triangle_points(w: f64, h: f64, margins: [f64; 4], inset: f64) -> Vec<Pt> {
    let (l, t) = (margins[3] + inset, margins[0] + inset);
    let (r, b) = (w - margins[1] - inset, h - margins[2] - inset);
    vec![((l + r) / 2., t), (r, b), (l, b)]
}

/// The largest circle's radius that fits the item, less `inset`.
fn circle_radius(w: f64, h: f64, inset: f64) -> f64 {
    (w.min(h) / 2. - inset).max(0.)
}

/// A pie slice from `begin` to `end` degrees, clockwise from 12 o'clock; a whole circle
/// once the sweep reaches 360.
pub fn pie_points(w: f64, h: f64, begin: f64, end: f64, inset: f64) -> Vec<Pt> {
    let c = (w / 2., h / 2.);
    let r = circle_radius(w, h, inset);
    if (end - begin).abs() >= 360. {
        let mut pts = arc_points(c, (r, r), 0., 360.);
        pts.pop();
        return pts;
    }
    let mut pts = vec![c];
    pts.extend(arc_points(c, (r, r), begin, end));
    pts
}

/// An arc's outline. A plain arc is one open run along the middle of the stroke; an
/// outline arc is a closed band `arc_width` wide, with round ends when `round`.
pub fn arc_outline(w: f64, h: f64, begin: f64, end: f64, arc: ArcStyle) -> Outline {
    let c = (w / 2., h / 2.);
    if !arc.outline {
        let r = circle_radius(w, h, arc.stroke_width / 2.);
        let run = Contour {
            points: arc_points(c, (r, r), begin, end),
            closed: false,
        };
        return Outline {
            fill: vec![],
            stroke: vec![run],
        };
    }
    let outer = circle_radius(w, h, arc.stroke_width / 2.);
    let inner = (outer - arc.arc_width).max(0.);
    let mut pts = arc_points(c, (outer, outer), begin, end);
    let mid = (outer + inner) / 2.;
    let half = (outer - inner) / 2.;
    let cap = |angle: f64, forward: bool| {
        // A half circle around the band's end, from the outer edge to the inner one.
        let centre = arc_points(c, (mid, mid), angle, angle)[0];
        let (a0, a1) = if forward {
            (angle, angle + 180.)
        } else {
            (angle + 180., angle + 360.)
        };
        arc_points(centre, (half, half), a0, a1)
    };
    if arc.round {
        pts.extend(cap(end, true));
    }
    pts.extend(arc_points(c, (inner, inner), end, begin));
    if arc.round {
        pts.extend(cap(begin, false));
    }
    let contour = Contour {
        points: pts,
        closed: true,
    };
    Outline {
        fill: vec![contour.clone()],
        stroke: vec![contour],
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcStyle {
    pub stroke_width: f64,
    pub arc_width: f64,
    pub outline: bool,
    pub round: bool,
}

/// Whether a Flipable turned by `angle` degrees shows its back.
pub fn shows_back(angle: f64) -> bool {
    let a = angle.rem_euclid(360.);
    a > 90. && a < 270.
}

/// Whether `(x, y)` is inside the even-odd union of `contours`.
pub fn contains(contours: &[Contour], x: f64, y: f64) -> bool {
    let mut inside = false;
    for contour in contours {
        let pts = &contour.points;
        if pts.len() < 3 {
            continue;
        }
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (xi, yi) = pts[i];
            let (xj, yj) = pts[j];
            if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

/// The dash pattern written in a `dashPattern: [4, 2]` binding, in stroke widths.
pub fn parse_dash_pattern(source: &str) -> Option<Vec<f64>> {
    let inner = source.trim().strip_prefix('[')?.strip_suffix(']')?;
    let out: Option<Vec<f64>> = inner
        .split(',')
        .map(|part| part.trim().parse::<f64>().ok().filter(|v| *v >= 0.))
        .collect();
    out.filter(|v| !v.is_empty() && v.iter().any(|d| *d > 0.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(pts: &[Pt]) -> (f64, f64, f64, f64) {
        pts.iter().fold(
            (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
            |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)),
        )
    }

    fn near(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6
            && (a.1 - b.1).abs() < 1e-6
            && (a.2 - b.2).abs() < 1e-6
            && (a.3 - b.3).abs() < 1e-6
    }

    #[test]
    fn rectangles_round_bevel_and_inset() {
        let square = Corners::default();
        assert_eq!(
            rect_points(10., 6., square, 1.),
            vec![(1., 1.), (9., 1.), (9., 5.), (1., 5.)]
        );
        let round = Corners {
            radius: [4., 0., 0., 0.],
            bevel: [false; 4],
        };
        let pts = rect_points(20., 10., round, 0.);
        assert!(near(bounds(&pts), (0., 0., 20., 10.)));
        assert!(pts.len() > 8, "the top left corner is an arc");
        assert!(!pts.contains(&(0., 0.)), "the corner is cut off");
        let bevel = Corners {
            radius: [4., 0., 0., 0.],
            bevel: [true, false, false, false],
        };
        let pts = rect_points(20., 10., bevel, 0.);
        assert_eq!(pts.len(), 5);
        assert!((pts[0].0 - 0.).abs() < 1e-9 && (pts[0].1 - 4.).abs() < 1e-9);
        assert!((pts[1].0 - 4.).abs() < 1e-9 && pts[1].1.abs() < 1e-9);
        // A radius bigger than the shape is cut to half its short side.
        let huge = Corners {
            radius: [100.; 4],
            bevel: [false; 4],
        };
        assert!(near(
            bounds(&rect_points(20., 10., huge, 0.)),
            (0., 0., 20., 10.)
        ));
    }

    #[test]
    fn pies_arcs_and_triangles() {
        // A quarter pie from 12 to 3 o'clock: the centre, then the arc.
        let pts = pie_points(100., 100., 0., 90., 0.);
        assert_eq!(pts[0], (50., 50.));
        assert!((pts[1].0 - 50.).abs() < 1e-9 && pts[1].1.abs() < 1e-9);
        let last = pts.last().unwrap();
        assert!((last.0 - 100.).abs() < 1e-9 && (last.1 - 50.).abs() < 1e-9);
        assert!(contains(
            &[Contour {
                points: pts.clone(),
                closed: true
            }],
            70.,
            30.
        ));
        assert!(!contains(
            &[Contour {
                points: pts,
                closed: true
            }],
            30.,
            70.
        ));
        // A whole pie is a circle.
        let circle = pie_points(100., 100., 0., 360., 0.);
        assert!(near(bounds(&circle), (0., 0., 100., 100.)));

        let style = ArcStyle {
            stroke_width: 4.,
            arc_width: 10.,
            outline: false,
            round: false,
        };
        let plain = arc_outline(100., 100., 0., 180., style);
        assert!(plain.fill.is_empty());
        assert!(!plain.stroke[0].closed);
        // The stroke stays inside the item.
        let (_, t, r, b) = bounds(&plain.stroke[0].points);
        assert!((t - 2.).abs() < 1e-9 && (r - 98.).abs() < 1e-9 && (b - 98.).abs() < 1e-9);
        let band = arc_outline(
            100.,
            100.,
            0.,
            90.,
            ArcStyle {
                outline: true,
                round: true,
                ..style
            },
        );
        assert!(band.fill[0].closed);
        // Inside the band, not in the hollow middle.
        assert!(contains(&band.fill, 85., 25.) || contains(&band.fill, 75., 15.));
        assert!(!contains(&band.fill, 55., 45.));

        let tri = triangle_points(100., 80., [10., 0., 0., 0.], 0.);
        assert_eq!(tri, vec![(50., 10.), (100., 80.), (0., 80.)]);
        assert_eq!(
            border_contours(10., 10., Corners::default(), 0., [true, false, false, true]).len(),
            2
        );
    }

    #[test]
    fn flips_and_dashes() {
        assert!(!shows_back(0.));
        assert!(!shows_back(90.));
        assert!(shows_back(180.));
        assert!(shows_back(-180.));
        assert!(!shows_back(360.));
        assert_eq!(parse_dash_pattern("[4, 2]"), Some(vec![4., 2.]));
        assert_eq!(parse_dash_pattern("[0]"), None);
        assert_eq!(parse_dash_pattern("pattern"), None);
    }

    #[test]
    fn flipables_draw_one_side() {
        let qml = "import QtQuick\nimport QtQuick.Studio.Components\n\nItem {\n    id: root\n    FlipableItem {\n        id: card\n        flipAngle: 180\n        Rectangle { id: front }\n        Rectangle { id: back }\n    }\n}\n";
        let mut doc = crate::SceneDocument::from_qml(qml).unwrap().document;
        let id = |doc: &crate::SceneDocument, n: &str| doc.find_by_name(n).unwrap().id;
        let card = id(&doc, "card");
        let eval = crate::Evaluator::new(&doc, None);
        assert_eq!(eval.paint_order(card), vec![id(&doc, "back")]);
        doc.apply(crate::Op::SetProp {
            id: card,
            state: None,
            prop: "flipAngle".into(),
            value: Some(PropValue::Number(0.)),
        })
        .unwrap();
        let eval = crate::Evaluator::new(&doc, None);
        assert_eq!(eval.paint_order(card), vec![id(&doc, "front")]);
    }
}
