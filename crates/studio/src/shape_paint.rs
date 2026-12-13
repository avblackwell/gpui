//! Draws the Qt Quick Studio Components shapes on the canvas: the outlines worked out in
//! [`scene::studio_shapes`], filled with a colour or a gradient and stroked with the
//! shape's width, dash, join and cap.
//!
//! Solid fills and strokes are GPUI paths. Gradient fills, which GPUI paths cannot hold
//! (radial, conical, or with more than two stops), are drawn into an image clipped to the
//! shape, kept in a small cache until the shape or its gradient changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{
    canvas, point, px, Bounds, Corners, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle,
    Pixels, RenderImage, StrokeOptions, Styled, Window,
};
use scene::eval::GradientGeometry;
use scene::studio_shapes::{self as shapes, ArcStyle, Contour, Outline};
use scene::{Evaluator, ItemId, Rgba, Vec2};

use crate::gradient_editor::color_at;
use crate::render::hsla;

/// How a shape is filled.
#[derive(Clone, Debug)]
pub enum Fill {
    Solid(Rgba),
    Gradient(GradientGeometry, Vec<(f64, Rgba)>),
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub color: Rgba,
    pub width: f64,
    /// Dash and gap lengths, in stroke widths.
    pub dash: Option<Vec<f64>>,
    pub join: LineJoin,
    pub cap: LineCap,
}

/// Everything needed to draw one shape, in its own coordinates.
#[derive(Clone, Debug)]
pub struct ShapePaint {
    pub outline: Outline,
    pub fill: Option<Fill>,
    pub stroke: Option<Stroke>,
}

fn join(name: Option<String>) -> LineJoin {
    match name.as_deref() {
        Some("ShapePath.BevelJoin") => LineJoin::Bevel,
        Some("ShapePath.RoundJoin") => LineJoin::Round,
        _ => LineJoin::Miter,
    }
}

fn cap(name: Option<String>) -> LineCap {
    match name.as_deref() {
        Some("ShapePath.SquareCap") => LineCap::Square,
        Some("ShapePath.RoundCap") => LineCap::Round,
        _ => LineCap::Butt,
    }
}

/// What a Studio Components shape draws at `size`, or `None` for any other item.
pub fn shape_paint(eval: &Evaluator, id: ItemId, size: Vec2) -> Option<ShapePaint> {
    let doc = eval.document();
    let type_name = doc.item(id)?.type_name.clone();
    if !shapes::is_shape(&type_name) {
        return None;
    }
    let num = |prop: &str, default: f64| eval.number(id, prop).unwrap_or(default);
    let flag = |prop: &str| eval.bool(id, prop).unwrap_or(false);
    let (w, h) = (size.x, size.y);
    let stroke_width = num("strokeWidth", 4.).max(0.);
    let stroke_color = eval.color(id, "strokeColor").unwrap_or(Rgba::rgb(0xff0000));
    // Qt draws the stroke inside the shape's bounds.
    let inset = stroke_width / 2.;
    let corners = || {
        let radius = num("radius", 10.);
        let corner = |name: &str| {
            if eval.is_declared(id, name) {
                num(name, radius)
            } else {
                radius
            }
        };
        let bevel = flag("bevel");
        shapes::Corners {
            radius: [
                corner("topLeftRadius"),
                corner("topRightRadius"),
                corner("bottomRightRadius"),
                corner("bottomLeftRadius"),
            ],
            bevel: [
                bevel || flag("topLeftBevel"),
                bevel || flag("topRightBevel"),
                bevel || flag("bottomRightBevel"),
                bevel || flag("bottomLeftBevel"),
            ],
        }
    };
    let closed = |points: Vec<(f64, f64)>| {
        let contour = Contour {
            points,
            closed: true,
        };
        Outline {
            fill: vec![contour.clone()],
            stroke: vec![contour],
        }
    };
    let outline = match type_name.as_str() {
        "RectangleItem" => closed(shapes::rect_points(w, h, corners(), inset)),
        "BorderItem" => {
            let side = |name: &str| eval.bool(id, name).unwrap_or(true);
            Outline {
                fill: vec![],
                stroke: shapes::border_contours(
                    w,
                    h,
                    corners(),
                    inset,
                    [
                        side("drawTop"),
                        side("drawRight"),
                        side("drawBottom"),
                        side("drawLeft"),
                    ],
                ),
            }
        }
        "EllipseItem" => closed(shapes::ellipse_points(w, h, inset)),
        "TriangleItem" => closed(shapes::triangle_points(
            w,
            h,
            [
                num("topMargin", 0.),
                num("rightMargin", 0.),
                num("bottomMargin", 0.),
                num("leftMargin", 0.),
            ],
            inset,
        )),
        "PieItem" => closed(shapes::pie_points(
            w,
            h,
            num("begin", 0.),
            num("end", 90.),
            inset,
        )),
        "ArcItem" => shapes::arc_outline(
            w,
            h,
            num("begin", 0.),
            num("end", 90.),
            ArcStyle {
                stroke_width,
                arc_width: num("arcWidth", 10.),
                outline: flag("outlineArc"),
                round: flag("round"),
            },
        ),
        _ => return None,
    };
    let fill = if outline.fill.is_empty() {
        None
    } else if let Some((geometry, stops)) = eval.gradient_geometry(id) {
        Some(Fill::Gradient(geometry, stops))
    } else {
        eval.color(id, "fillColor")
            .filter(|c| c.a > 0.)
            .map(Fill::Solid)
    };
    let dashed = eval.enum_name(id, "strokeStyle").as_deref() == Some("ShapePath.DashLine");
    let dash = dashed.then(|| {
        doc.file_binding(id, "dashPattern")
            .and_then(|e| shapes::parse_dash_pattern(&e.source))
            .unwrap_or_else(|| vec![4., 2.])
    });
    // A plain arc ends in its cap; round ends are round caps.
    let arc_cap = if type_name == "ArcItem" && flag("round") {
        LineCap::Round
    } else {
        cap(eval.enum_name(id, "capStyle"))
    };
    let stroke = (stroke_width > 0. && stroke_color.a > 0.).then(|| Stroke {
        color: stroke_color,
        width: stroke_width,
        dash,
        join: join(eval.enum_name(id, "joinStyle")),
        cap: arc_cap,
    });
    Some(ShapePaint {
        outline,
        fill,
        stroke,
    })
}

/// The gradient's position, from 0 to 1, at `(x, y)` of a `w` by `h` shape.
pub fn gradient_t(geometry: GradientGeometry, w: f64, h: f64, x: f64, y: f64) -> f64 {
    let t = match geometry {
        GradientGeometry::Plain { horizontal: true } => x / w.max(1e-9),
        GradientGeometry::Plain { horizontal: false } => y / h.max(1e-9),
        GradientGeometry::Linear { from, to } => {
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let len2 = dx * dx + dy * dy;
            if len2 <= 0. {
                0.
            } else {
                ((x - from.0) * dx + (y - from.1) * dy) / len2
            }
        }
        GradientGeometry::Radial { center, radius } => {
            ((x - center.0).hypot(y - center.1)) / radius.max(1e-9)
        }
        GradientGeometry::Conical { center, angle } => {
            // Counter-clockwise from 3 o'clock, as Qt measures, starting at `angle`.
            let a = (-(y - center.1)).atan2(x - center.0).to_degrees();
            (a - angle).rem_euclid(360.) / 360.
        }
    };
    t.clamp(0., 1.)
}

/// How much of each pixel of a `width` by `height` image the even-odd union of
/// `contours` covers, row by row, from 0 to 1. Contours are in pixels.
pub fn coverage(contours: &[Contour], width: usize, height: usize) -> Vec<f32> {
    const ROWS: usize = 4;
    let mut out = vec![0f32; width * height];
    let edges: Vec<((f64, f64), (f64, f64))> = contours
        .iter()
        .filter(|c| c.points.len() >= 3)
        .flat_map(|c| {
            let pts = &c.points;
            (0..pts.len()).map(move |i| (pts[i], pts[(i + 1) % pts.len()]))
        })
        .collect();
    let mut xs: Vec<f64> = Vec::new();
    for row in 0..height {
        for sub in 0..ROWS {
            let y = row as f64 + (sub as f64 + 0.5) / ROWS as f64;
            xs.clear();
            for &((x0, y0), (x1, y1)) in &edges {
                if (y0 > y) != (y1 > y) {
                    xs.push(x0 + (y - y0) * (x1 - x0) / (y1 - y0));
                }
            }
            xs.sort_by(f64::total_cmp);
            for span in xs.as_chunks::<2>().0 {
                let (a, b) = (span[0].max(0.), span[1].min(width as f64));
                if b <= a {
                    continue;
                }
                let (first, last) = (a.floor() as usize, (b.ceil() as usize).min(width));
                for px in first..last {
                    let covered = (b.min(px as f64 + 1.) - a.max(px as f64)).max(0.);
                    out[row * width + px] += (covered / ROWS as f64) as f32;
                }
            }
        }
    }
    out
}

/// The gradient-filled shape as straight-alpha BGRA pixels, `scale` pixels per unit.
pub fn gradient_pixels(
    contours: &[Contour],
    size: Vec2,
    geometry: GradientGeometry,
    stops: &[(f64, Rgba)],
    scale: f64,
) -> (usize, usize, Vec<u8>) {
    let (width, height) = (
        (size.x * scale).ceil().max(1.) as usize,
        (size.y * scale).ceil().max(1.) as usize,
    );
    let scaled: Vec<Contour> = contours
        .iter()
        .map(|c| Contour {
            points: c
                .points
                .iter()
                .map(|(x, y)| (x * scale, y * scale))
                .collect(),
            closed: c.closed,
        })
        .collect();
    let cover = coverage(&scaled, width, height);
    let mut bytes = vec![0u8; width * height * 4];
    for row in 0..height {
        for col in 0..width {
            let i = row * width + col;
            let c = cover[i].min(1.);
            if c <= 0. {
                continue;
            }
            let (x, y) = ((col as f64 + 0.5) / scale, (row as f64 + 0.5) / scale);
            let color = color_at(stops, gradient_t(geometry, size.x, size.y, x, y));
            let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
            bytes[i * 4..i * 4 + 4].copy_from_slice(&[
                byte(color.b),
                byte(color.g),
                byte(color.r),
                byte(color.a * c),
            ]);
        }
    }
    (width, height, bytes)
}

thread_local! {
    /// Rendered gradient fills by what they depend on.
    static GRADIENTS: RefCell<HashMap<u64, Arc<RenderImage>>> = RefCell::new(HashMap::new());
}

/// The most gradient images kept; past this the cache starts again.
const CACHE_LIMIT: usize = 48;

fn cache_key(contours: &[Contour], size: Vec2, fill: &Fill, scale: f64) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for c in contours {
        for (x, y) in &c.points {
            x.to_bits().hash(&mut hasher);
            y.to_bits().hash(&mut hasher);
        }
    }
    size.x.to_bits().hash(&mut hasher);
    size.y.to_bits().hash(&mut hasher);
    scale.to_bits().hash(&mut hasher);
    format!("{fill:?}").hash(&mut hasher);
    hasher.finish()
}

fn gradient_image(
    contours: &[Contour],
    size: Vec2,
    fill: &Fill,
    scale: f64,
    window: &mut Window,
) -> Option<Arc<RenderImage>> {
    let Fill::Gradient(geometry, stops) = fill else {
        return None;
    };
    let key = cache_key(contours, size, fill, scale);
    if let Some(image) = GRADIENTS.with(|cache| cache.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let (width, height, bytes) = gradient_pixels(contours, size, *geometry, stops, scale);
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, bytes)?;
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
    let evicted: Vec<Arc<RenderImage>> = GRADIENTS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let evicted = if cache.len() >= CACHE_LIMIT {
            cache.drain().map(|(_, image)| image).collect()
        } else {
            Vec::new()
        };
        cache.insert(key, image.clone());
        evicted
    });
    for old in evicted {
        let _ = window.drop_image(old);
    }
    Some(image)
}

fn path(contour: &Contour, origin: gpui::Point<Pixels>, scale: f64, builder: &mut PathBuilder) {
    let at = |(x, y): (f64, f64)| origin + point(px((x * scale) as f32), px((y * scale) as f32));
    let mut points = contour.points.iter();
    let Some(first) = points.next() else { return };
    builder.move_to(at(*first));
    for p in points {
        builder.line_to(at(*p));
    }
    if contour.closed {
        builder.close();
    }
}

/// The shape drawn over an element of its size, `scale` pixels per unit.
pub fn shape_element(paint: ShapePaint, size: Vec2, scale: f64) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let origin = bounds.origin;
            match &paint.fill {
                Some(Fill::Solid(color)) => {
                    let mut builder = PathBuilder::fill();
                    for contour in &paint.outline.fill {
                        path(contour, origin, scale, &mut builder);
                    }
                    if let Ok(p) = builder.build() {
                        window.paint_path(p, hsla(*color));
                    }
                }
                Some(fill @ Fill::Gradient(..)) => {
                    let device = scale * f64::from(window.scale_factor());
                    if let Some(image) =
                        gradient_image(&paint.outline.fill, size, fill, device, window)
                    {
                        let image_bounds = Bounds {
                            origin,
                            size: gpui::size(
                                px((size.x * scale) as f32),
                                px((size.y * scale) as f32),
                            ),
                        };
                        let _ = window.paint_image(
                            image_bounds,
                            image_bounds,
                            Corners::default(),
                            image,
                            0,
                            false,
                        );
                    }
                }
                None => {}
            }
            if let Some(stroke) = &paint.stroke {
                let width = (stroke.width * scale) as f32;
                let mut builder =
                    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
                        line_width: width,
                        line_cap: stroke.cap,
                        line_join: stroke.join,
                        ..Default::default()
                    }));
                if let Some(dash) = &stroke.dash {
                    let lengths: Vec<Pixels> = dash.iter().map(|d| px(*d as f32 * width)).collect();
                    builder = builder.dash_array(&lengths);
                }
                for contour in &paint.outline.stroke {
                    path(contour, origin, scale, &mut builder);
                }
                if let Ok(p) = builder.build() {
                    window.paint_path(p, hsla(stroke.color));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_exact_inside_and_partial_on_edges() {
        let square = Contour {
            points: vec![(1., 1.), (3., 1.), (3., 3.), (1., 3.)],
            closed: true,
        };
        let cover = coverage(&[square], 4, 4);
        assert_eq!(cover[5], 1.);
        assert_eq!(cover[0], 0.);
        let half = Contour {
            points: vec![(0.5, 0.), (2., 0.), (2., 1.), (0.5, 1.)],
            closed: true,
        };
        let cover = coverage(&[half], 2, 1);
        assert!((cover[0] - 0.5).abs() < 1e-6 && (cover[1] - 1.).abs() < 1e-6);
    }

    #[test]
    fn gradient_positions() {
        let radial = GradientGeometry::Radial {
            center: (50., 50.),
            radius: 50.,
        };
        assert_eq!(gradient_t(radial, 100., 100., 50., 50.), 0.);
        assert!((gradient_t(radial, 100., 100., 75., 50.) - 0.5).abs() < 1e-9);
        assert_eq!(gradient_t(radial, 100., 100., 0., 0.), 1.);
        let conical = GradientGeometry::Conical {
            center: (50., 50.),
            angle: 0.,
        };
        // Straight up is a quarter turn counter-clockwise from 3 o'clock.
        assert!((gradient_t(conical, 100., 100., 50., 0.) - 0.25).abs() < 1e-9);
        assert!((gradient_t(conical, 100., 100., 0., 50.) - 0.5).abs() < 1e-9);
        let linear = GradientGeometry::Linear {
            from: (0., 0.),
            to: (100., 0.),
        };
        assert!((gradient_t(linear, 100., 100., 25., 80.) - 0.25).abs() < 1e-9);
        let plain = GradientGeometry::Plain { horizontal: false };
        assert!((gradient_t(plain, 100., 200., 0., 50.) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn gradient_pixels_follow_the_shape() {
        let pie = Contour {
            points: shapes::pie_points(10., 10., 0., 90., 0.),
            closed: true,
        };
        let stops = vec![(0., Rgba::rgb(0xff0000)), (1., Rgba::rgb(0x0000ff))];
        let (w, h, bytes) = gradient_pixels(
            &[pie],
            Vec2 { x: 10., y: 10. },
            GradientGeometry::Radial {
                center: (5., 5.),
                radius: 5.,
            },
            &stops,
            1.,
        );
        assert_eq!((w, h), (10, 10));
        let alpha = |x: usize, y: usize| bytes[(y * w + x) * 4 + 3];
        assert_eq!(alpha(7, 2), 255, "inside the top right quarter");
        assert_eq!(alpha(2, 7), 0, "outside it");
        // Near the centre is red (BGRA: red is the third byte).
        let i = (4 * w + 5) * 4;
        assert!(bytes[i + 2] > bytes[i]);
    }
}
