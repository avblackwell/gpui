//! Rotated items on the canvas. GPUI lays out boxes that cannot turn, so an item with a
//! `rotation`, and everything inside it, is drawn as transformed vector paths instead:
//! rectangles, borders and shapes as polygons, text as glyph outlines read from the font
//! files, and gradients and images as pictures resampled through the transform.
//!
//! The drawing is gathered first as owned [`Cmd`]s, while the evaluator is at hand, and
//! painted later in a `canvas` element whose origin is the rotated item's top left.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock, RwLock};

use gpui::{
    canvas, point, prelude::*, px, Bounds, Corners, FillOptions, FillRule, FontStyle, FontWeight,
    IntoElement, PathBuilder, PathStyle, Pixels, RenderImage, SharedString, StrokeOptions, TextRun,
    Window,
};
use scene::eval::GradientGeometry;
use scene::studio_shapes::{self as shapes, Contour};
use scene::{Evaluator, ItemId, Rgba, Vec2};

use crate::render::hsla;
use crate::shape_paint::{self, Fill};

/// A 2D affine map: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        e: 0.,
        f: 0.,
    };

    pub fn translate(x: f64, y: f64) -> Self {
        Affine {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    pub fn scale(k: f64) -> Self {
        Affine {
            a: k,
            d: k,
            ..Self::IDENTITY
        }
    }

    /// Clockwise by `degrees` on screen (y down), as Qt's `rotation`.
    pub fn rotate(degrees: f64) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Affine {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.,
            f: 0.,
        }
    }

    /// `self` applied first, then `next`.
    pub fn then(self, next: Affine) -> Affine {
        Affine {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            e: next.a * self.e + next.c * self.f + next.e,
            f: next.b * self.e + next.d * self.f + next.f,
        }
    }

    pub fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub fn inverse(&self) -> Option<Affine> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Affine {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        })
    }

    /// How much lengths grow: the scale of a rotation and uniform scale.
    pub fn length_scale(&self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    fn to_gpui(self) -> gpui::Transform {
        gpui::Transform::new(
            self.a as f32,
            self.b as f32,
            self.c as f32,
            self.d as f32,
            self.e as f32,
            self.f as f32,
        )
    }
}

/// An item's map from its own coordinates to its parent's: placed at `origin`, turned by
/// `rotation` degrees around the point `pivot` of its own.
pub fn item_transform(origin: Vec2, rotation: f64, pivot: (f64, f64)) -> Affine {
    Affine::translate(-pivot.0, -pivot.1)
        .then(Affine::rotate(rotation))
        .then(Affine::translate(pivot.0 + origin.x, pivot.1 + origin.y))
}

/// The point an item turns around, by its `transformOrigin` (Qt's default is the center).
pub fn pivot(transform_origin: &str, size: Vec2) -> (f64, f64) {
    let name = transform_origin.rsplit('.').next().unwrap_or_default();
    let x = match name {
        "TopLeft" | "Left" | "BottomLeft" => 0.,
        "TopRight" | "Right" | "BottomRight" => size.x,
        _ => size.x / 2.,
    };
    let y = match name {
        "TopLeft" | "Top" | "TopRight" => 0.,
        "BottomLeft" | "Bottom" | "BottomRight" => size.y,
        _ => size.y / 2.,
    };
    (x, y)
}

/// What fills a [`Cmd::Raster`] area, sampled at points in the item's coordinates.
#[derive(Clone)]
pub enum Raster {
    Gradient {
        geometry: GradientGeometry,
        stops: Vec<(f64, Rgba)>,
        size: Vec2,
    },
    Image {
        picture: Arc<crate::image_paint::Picture>,
        draws: Vec<crate::image_paint::Draw>,
        mirror: bool,
        frame: usize,
        width: f64,
    },
}

/// One thing to draw, in the item's coordinates mapped by `at` to canvas units.
#[derive(Clone)]
pub enum Cmd {
    Fill {
        contours: Vec<Contour>,
        color: Rgba,
        at: Affine,
        /// Overlaps stay filled (glyph outlines), rather than alternating even-odd.
        nonzero: bool,
    },
    Stroke {
        contours: Vec<Contour>,
        width: f64,
        color: Rgba,
        dash: Option<Vec<f64>>,
        at: Affine,
    },
    Raster {
        contours: Vec<Contour>,
        fill: Raster,
        opacity: f64,
        at: Affine,
        key: u64,
    },
    Text(TextCmd),
}

#[derive(Clone)]
pub struct TextCmd {
    pub styled: scene::rich_text::Styled,
    pub font: scene::eval::Font,
    pub weight: u16,
    pub color: Rgba,
    pub size: Vec2,
    pub h_align: String,
    pub v_align: String,
    pub wrap: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub at: Affine,
}

fn with_alpha(color: Rgba, opacity: f64) -> Rgba {
    Rgba {
        a: color.a * opacity as f32,
        ..color
    }
}

fn rect_contour(w: f64, h: f64, radius: f64, inset: f64) -> Contour {
    Contour {
        points: shapes::rect_points(
            w,
            h,
            shapes::Corners {
                radius: [radius; 4],
                bevel: [false; 4],
            },
            inset,
        ),
        closed: true,
    }
}

fn hash_of(parts: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// Gathers the drawing of `id` and its children, with `at` mapping `id`'s coordinates
/// to the canvas.
pub fn collect(
    renderer: &crate::render::SceneRenderer,
    id: ItemId,
    at: Affine,
    opacity: f64,
    out: &mut Vec<Cmd>,
) {
    let eval = renderer.eval;
    let Some(item) = eval.document().item(id) else {
        return;
    };
    let size = eval.geometry(id).size;
    let opacity = opacity * eval.number(id, "opacity").unwrap_or(1.).clamp(0., 1.);
    own_look(renderer, eval, id, &item.type_name, size, at, opacity, out);
    let offset = eval.content_offset(id);
    for child in eval.paint_order(id) {
        if !eval.visible(child) || renderer.hidden.contains(&child) {
            continue;
        }
        let geometry = eval.geometry(child);
        let rotation = eval.number(child, "rotation").unwrap_or(0.);
        let origin = Vec2 {
            x: geometry.origin.x + offset.x,
            y: geometry.origin.y + offset.y,
        };
        let pivot = pivot(
            &eval.enum_name(child, "transformOrigin").unwrap_or_default(),
            geometry.size,
        );
        let child_at = item_transform(origin, rotation, pivot).then(at);
        collect(renderer, child, child_at, opacity, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn own_look(
    renderer: &crate::render::SceneRenderer,
    eval: &Evaluator,
    id: ItemId,
    type_name: &str,
    size: Vec2,
    at: Affine,
    opacity: f64,
    out: &mut Vec<Cmd>,
) {
    if renderer.bare.contains(&id) || opacity <= 0. {
        return;
    }
    let (w, h) = (size.x, size.y);
    match type_name {
        "Rectangle" => {
            let radius = eval
                .number(id, "radius")
                .unwrap_or(0.)
                .clamp(0., w.min(h) / 2.);
            let border = eval.border_width(id);
            let shape = vec![rect_contour(w, h, radius, 0.)];
            match eval.gradient_geometry(id) {
                Some((geometry, stops)) => out.push(Cmd::Raster {
                    key: hash_of(format!("{geometry:?}{stops:?}{w}{h}{radius}")),
                    contours: shape,
                    fill: Raster::Gradient {
                        geometry,
                        stops,
                        size,
                    },
                    opacity,
                    at,
                }),
                None => {
                    let color = eval.color(id, "color").unwrap_or(Rgba::rgb(0xffffff));
                    out.push(Cmd::Fill {
                        contours: shape,
                        color: with_alpha(color, opacity),
                        at,
                        nonzero: false,
                    });
                }
            }
            if border > 0. {
                let color = eval
                    .color(id, "border.color")
                    .unwrap_or(Rgba::rgb(0x000000));
                out.push(Cmd::Stroke {
                    contours: vec![rect_contour(w, h, radius, border / 2.)],
                    width: border,
                    color: with_alpha(color, opacity),
                    dash: None,
                    at,
                });
            }
        }
        name if shapes::is_shape(name) => {
            let Some(paint) = shape_paint::shape_paint(eval, id, size) else {
                return;
            };
            match paint.fill {
                Some(Fill::Solid(color)) => out.push(Cmd::Fill {
                    contours: paint.outline.fill.clone(),
                    color: with_alpha(color, opacity),
                    at,
                    nonzero: false,
                }),
                Some(Fill::Gradient(geometry, stops)) => out.push(Cmd::Raster {
                    key: hash_of(format!("{geometry:?}{stops:?}{:?}", paint.outline.fill)),
                    contours: paint.outline.fill.clone(),
                    fill: Raster::Gradient {
                        geometry,
                        stops,
                        size,
                    },
                    opacity,
                    at,
                }),
                None => {}
            }
            if let Some(stroke) = paint.stroke {
                out.push(Cmd::Stroke {
                    contours: paint.outline.stroke,
                    width: stroke.width,
                    color: with_alpha(stroke.color, opacity),
                    dash: stroke.dash,
                    at,
                });
            }
        }
        "Text" | "Label" | "TextEdit" | "TextInput" => {
            out.push(Cmd::Text(text_cmd(eval, id, size, at, opacity)));
        }
        "Image" | "AnimatedImage" | "BorderImage" => {
            let Some((picture, draws, mirror, frame)) = renderer.image_draws(id, size) else {
                return;
            };
            out.push(Cmd::Raster {
                key: hash_of((picture.image.id.0, format!("{draws:?}{mirror}{frame}"))),
                contours: vec![rect_contour(w, h, 0., 0.)],
                fill: Raster::Image {
                    picture,
                    draws,
                    mirror,
                    frame,
                    width: w,
                },
                opacity,
                at,
            });
        }
        name if crate::controls_paint::is_control(name) => {
            // Controls are drawn from boxes that cannot turn: a turned control shows as
            // its frame and its text.
            out.push(Cmd::Fill {
                contours: vec![rect_contour(w, h, 2., 0.)],
                color: with_alpha(Rgba::rgb(0xe0e0e0), opacity),
                at,
                nonzero: false,
            });
            let text = eval.text(id, "text").unwrap_or_default();
            if !text.is_empty() {
                out.push(Cmd::Text(TextCmd {
                    styled: scene::rich_text::Styled {
                        text,
                        spans: Vec::new(),
                    },
                    font: scene::eval::Font {
                        family: None,
                        pixel_size: 14.,
                        bold: false,
                        italic: false,
                    },
                    weight: 400,
                    color: with_alpha(Rgba::rgb(0x26282a), opacity),
                    size,
                    h_align: "AlignHCenter".into(),
                    v_align: "AlignVCenter".into(),
                    wrap: false,
                    underline: false,
                    strikeout: false,
                    at,
                }));
            }
        }
        _ => {}
    }
}

fn text_cmd(eval: &Evaluator, id: ItemId, size: Vec2, at: Affine, opacity: f64) -> TextCmd {
    TextCmd {
        styled: eval.display_text(id),
        font: eval.font(id),
        weight: eval.font_weight(id),
        color: with_alpha(
            eval.color(id, "color").unwrap_or(Rgba::rgb(0x000000)),
            opacity,
        ),
        size,
        h_align: eval
            .enum_name(id, "horizontalAlignment")
            .unwrap_or_default(),
        v_align: eval.enum_name(id, "verticalAlignment").unwrap_or_default(),
        wrap: eval.wraps(id),
        underline: eval.value(id, "font.underline").truthy(),
        strikeout: eval.value(id, "font.strikeout").truthy(),
        at,
    }
}

/// The rotated drawing over an element at the rotated item's place, `scale` canvas pixels
/// per unit. `at` maps the item's coordinates to the element's, in units.
pub fn element(cmds: Vec<Cmd>, scale: f64) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let to_canvas = Affine::scale(scale).then(Affine::translate(
                f64::from(bounds.origin.x.as_f32()),
                f64::from(bounds.origin.y.as_f32()),
            ));
            for cmd in &cmds {
                paint(cmd, to_canvas, window);
            }
        },
    )
    .absolute()
    .size_full()
}

fn contour_path(builder: &mut PathBuilder, contour: &Contour) {
    let mut points = contour.points.iter();
    let Some(&(x, y)) = points.next() else { return };
    builder.move_to(point(px(x as f32), px(y as f32)));
    for &(x, y) in points {
        builder.line_to(point(px(x as f32), px(y as f32)));
    }
    if contour.closed {
        builder.close();
    }
}

fn paint(cmd: &Cmd, to_canvas: Affine, window: &mut Window) {
    match cmd {
        Cmd::Fill {
            contours,
            color,
            at,
            nonzero,
        } => {
            let mut builder = PathBuilder::fill();
            if *nonzero {
                builder = builder.with_style(PathStyle::Fill(FillOptions {
                    fill_rule: FillRule::NonZero,
                }));
            }
            for contour in contours {
                contour_path(&mut builder, contour);
            }
            builder.transform(at.then(to_canvas).to_gpui());
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(*color));
            }
        }
        Cmd::Stroke {
            contours,
            width,
            color,
            dash,
            at,
        } => {
            let map = at.then(to_canvas);
            let line = (*width * map.length_scale()) as f32;
            let mut builder =
                PathBuilder::stroke(px(line)).with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: line,
                    ..Default::default()
                }));
            if let Some(dash) = dash {
                let lengths: Vec<Pixels> = dash.iter().map(|d| px(*d as f32 * line)).collect();
                builder = builder.dash_array(&lengths);
            }
            for contour in contours {
                contour_path(&mut builder, contour);
            }
            builder.transform(map.to_gpui());
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(*color));
            }
        }
        Cmd::Raster {
            contours,
            fill,
            opacity,
            at,
            key,
        } => {
            let device = to_canvas_device(window, to_canvas);
            let map = at.then(device);
            if let Some((bounds, image)) = raster_image(contours, fill, *opacity, map, *key, window)
            {
                let k = 1. / f64::from(window.scale_factor());
                let bounds = Bounds {
                    origin: point(px((bounds.0 * k) as f32), px((bounds.1 * k) as f32)),
                    size: gpui::size(px((bounds.2 * k) as f32), px((bounds.3 * k) as f32)),
                };
                let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
            }
        }
        Cmd::Text(text) => paint_text(text, to_canvas, window),
    }
}

/// The canvas map in device pixels, for pictures drawn pixel for pixel.
fn to_canvas_device(window: &Window, to_canvas: Affine) -> Affine {
    to_canvas.then(Affine::scale(f64::from(window.scale_factor())))
}

/// A box `(x, y, w, h)` in device pixels.
type PixelBox = (f64, f64, f64, f64);

thread_local! {
    static RASTERS: RefCell<HashMap<u64, (PixelBox, Arc<RenderImage>)>> =
        RefCell::new(HashMap::new());
}

/// `fill` over `contours`, mapped by `map` to device pixels: the picture and where it goes
/// as `(x, y, w, h)` in device pixels.
fn raster_image(
    contours: &[Contour],
    fill: &Raster,
    opacity: f64,
    map: Affine,
    key: u64,
    window: &mut Window,
) -> Option<(PixelBox, Arc<RenderImage>)> {
    let full_key = hash_of((
        key,
        opacity.to_bits(),
        [map.a, map.b, map.c, map.d, map.e.fract(), map.f.fract()].map(f64::to_bits),
    ));
    let (dx, dy) = (map.e.floor(), map.f.floor());
    if let Some(((x, y, w, h), image)) =
        RASTERS.with(|cache| cache.borrow().get(&full_key).cloned())
    {
        return Some(((x + dx, y + dy, w, h), image));
    }
    // Work relative to the whole-pixel offset, so moving the item reuses the picture.
    let local = map.then(Affine::translate(-dx, -dy));
    let (pixels, (x, y, w, h)) = rasterize(contours, fill, opacity, local)?;
    let buffer = image::RgbaImage::from_raw(w as u32, h as u32, pixels)?;
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
    let evicted: Vec<Arc<RenderImage>> = RASTERS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let evicted = if cache.len() >= 32 {
            cache.drain().map(|(_, (_, image))| image).collect()
        } else {
            Vec::new()
        };
        cache.insert(full_key, ((x, y, w, h), image.clone()));
        evicted
    });
    for old in evicted {
        let _ = window.drop_image(old);
    }
    Some(((x + dx, y + dy, w, h), image))
}

/// The straight-alpha BGRA pixels of `fill` over `contours` mapped by `map`, and their
/// box `(x, y, w, h)` in the mapped space.
pub fn rasterize(
    contours: &[Contour],
    fill: &Raster,
    opacity: f64,
    map: Affine,
) -> Option<(Vec<u8>, PixelBox)> {
    let inverse = map.inverse()?;
    let mapped: Vec<Contour> = contours
        .iter()
        .map(|c| Contour {
            points: c.points.iter().map(|p| map.apply(*p)).collect(),
            closed: c.closed,
        })
        .collect();
    let points = mapped.iter().flat_map(|c| c.points.iter());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in points {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (x0, y0) = (x0.floor(), y0.floor());
    let (w, h) = ((x1.ceil() - x0) as usize, (y1.ceil() - y0) as usize);
    if w == 0 || h == 0 || w * h > 4096 * 4096 {
        return None;
    }
    let shifted: Vec<Contour> = mapped
        .into_iter()
        .map(|c| Contour {
            points: c.points.iter().map(|(x, y)| (x - x0, y - y0)).collect(),
            closed: c.closed,
        })
        .collect();
    let cover = shape_paint::coverage(&shifted, w, h);
    let mut bytes = vec![0u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let i = row * w + col;
            let c = cover[i].min(1.);
            if c <= 0. {
                continue;
            }
            let local = inverse.apply((x0 + col as f64 + 0.5, y0 + row as f64 + 0.5));
            let Some(color) = sample(fill, local) else {
                continue;
            };
            let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
            bytes[i * 4..i * 4 + 4].copy_from_slice(&[
                byte(color.b),
                byte(color.g),
                byte(color.r),
                byte(color.a * c * opacity as f32),
            ]);
        }
    }
    Some((bytes, (x0, y0, w as f64, h as f64)))
}

/// The color of `fill` at `(x, y)` in the item's coordinates.
fn sample(fill: &Raster, (x, y): (f64, f64)) -> Option<Rgba> {
    match fill {
        Raster::Gradient {
            geometry,
            stops,
            size,
        } => Some(crate::gradient_editor::color_at(
            stops,
            shape_paint::gradient_t(*geometry, size.x, size.y, x, y),
        )),
        Raster::Image {
            picture,
            draws,
            mirror,
            frame,
            width,
        } => {
            let x = if *mirror { width - x } else { x };
            let draw = draws.iter().rev().find(|d| {
                x >= d.clip.x && x < d.clip.x + d.clip.w && y >= d.clip.y && y < d.clip.y + d.clip.h
            })?;
            let (pw, ph) = picture.size;
            let u = (x - draw.image.x) / draw.image.w * pw;
            let v = (y - draw.image.y) / draw.image.h * ph;
            bilinear(&picture.image, *frame, u, v)
        }
    }
}

/// The picture's color at pixel position `(u, v)`, blended between neighbours.
fn bilinear(image: &RenderImage, frame: usize, u: f64, v: f64) -> Option<Rgba> {
    let frame = frame.min(image.frame_count().saturating_sub(1));
    let bytes = image.as_bytes(frame)?;
    let size = image.size(frame);
    let (w, h) = (size.width.0 as i64, size.height.0 as i64);
    if w <= 0 || h <= 0 {
        return None;
    }
    let (fx, fy) = (u - 0.5, v - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = ((fx - x0) as f32, (fy - y0) as f32);
    let at = |x: i64, y: i64| {
        let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
        let i = ((y * w + x) * 4) as usize;
        // BGRA, straight alpha: blend premultiplied.
        let a = f32::from(bytes[i + 3]) / 255.;
        [
            f32::from(bytes[i + 2]) / 255. * a,
            f32::from(bytes[i + 1]) / 255. * a,
            f32::from(bytes[i]) / 255. * a,
            a,
        ]
    };
    let (x0, y0) = (x0 as i64, y0 as i64);
    let mut out = [0f32; 4];
    for (dx, dy, k) in [
        (0, 0, (1. - tx) * (1. - ty)),
        (1, 0, tx * (1. - ty)),
        (0, 1, (1. - tx) * ty),
        (1, 1, tx * ty),
    ] {
        let p = at(x0 + dx, y0 + dy);
        for c in 0..4 {
            out[c] += p[c] * k;
        }
    }
    let a = out[3];
    if a <= 0. {
        return Some(Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 0.,
        });
    }
    Some(Rgba {
        r: out[0] / a,
        g: out[1] / a,
        b: out[2] / a,
        a,
    })
}

/// The system's fonts and the project's, for glyph outlines.
fn fonts() -> &'static RwLock<fontdb::Database> {
    static FONTS: OnceLock<RwLock<fontdb::Database>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        RwLock::new(db)
    })
}

/// Makes a project font's outlines available to rotated text.
pub fn add_font_data(data: Vec<u8>) {
    if let Ok(mut db) = fonts().write() {
        db.load_font_data(data);
    }
}

/// Glyph outlines as contours in font units (y up), cached per face and glyph.
type GlyphCache = HashMap<(String, u16, bool, u32), Option<Arc<Vec<Contour>>>>;

thread_local! {
    static GLYPHS: RefCell<GlyphCache> = RefCell::new(HashMap::new());
    static UNITS: RefCell<HashMap<(String, u16, bool), Option<f64>>> = RefCell::new(HashMap::new());
}

struct Collect {
    contours: Vec<Contour>,
    current: Vec<(f64, f64)>,
}

impl Collect {
    fn last(&self) -> (f64, f64) {
        self.current.last().copied().unwrap_or_default()
    }
}

impl ttf_parser::OutlineBuilder for Collect {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.current.push((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.current.push((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let p0 = self.last();
        let (c, p) = ((f64::from(x1), f64::from(y1)), (f64::from(x), f64::from(y)));
        for i in 1..=6 {
            let t = f64::from(i) / 6.;
            let mt = 1. - t;
            self.current.push((
                mt * mt * p0.0 + 2. * mt * t * c.0 + t * t * p.0,
                mt * mt * p0.1 + 2. * mt * t * c.1 + t * t * p.1,
            ));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.last();
        let (c1, c2, p) = (
            (f64::from(x1), f64::from(y1)),
            (f64::from(x2), f64::from(y2)),
            (f64::from(x), f64::from(y)),
        );
        for i in 1..=8 {
            let t = f64::from(i) / 8.;
            let mt = 1. - t;
            let (a, b, c, d) = (mt * mt * mt, 3. * mt * mt * t, 3. * mt * t * t, t * t * t);
            self.current.push((
                a * p0.0 + b * c1.0 + c * c2.0 + d * p.0,
                a * p0.1 + b * c1.1 + c * c2.1 + d * p.1,
            ));
        }
    }
    fn close(&mut self) {
        if self.current.len() >= 2 {
            self.contours.push(Contour {
                points: std::mem::take(&mut self.current),
                closed: true,
            });
        }
        self.current.clear();
    }
}

fn with_face<T>(
    family: &str,
    weight: u16,
    italic: bool,
    f: impl FnOnce(&ttf_parser::Face) -> T,
) -> Option<T> {
    let db = fonts().read().ok()?;
    let families = [fontdb::Family::Name(family), fontdb::Family::SansSerif];
    let query = fontdb::Query {
        families: &families,
        weight: fontdb::Weight(weight),
        style: if italic {
            fontdb::Style::Italic
        } else {
            fontdb::Style::Normal
        },
        stretch: fontdb::Stretch::Normal,
    };
    let id = db.query(&query)?;
    db.with_face_data(id, |data, index| {
        ttf_parser::Face::parse(data, index)
            .ok()
            .map(|face| f(&face))
    })?
}

fn glyph(family: &str, weight: u16, italic: bool, glyph: u32) -> Option<Arc<Vec<Contour>>> {
    let key = (family.to_string(), weight, italic, glyph);
    if let Some(found) = GLYPHS.with(|cache| cache.borrow().get(&key).cloned()) {
        return found;
    }
    let outline = with_face(family, weight, italic, |face| {
        let mut collect = Collect {
            contours: Vec::new(),
            current: Vec::new(),
        };
        face.outline_glyph(ttf_parser::GlyphId(glyph as u16), &mut collect);
        ttf_parser::OutlineBuilder::close(&mut collect);
        Arc::new(collect.contours)
    });
    GLYPHS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 4096 {
            cache.clear();
        }
        cache.insert(key, outline.clone());
    });
    outline
}

fn units_per_em(family: &str, weight: u16, italic: bool) -> Option<f64> {
    let key = (family.to_string(), weight, italic);
    if let Some(found) = UNITS.with(|cache| cache.borrow().get(&key).copied()) {
        return found;
    }
    let units = with_face(family, weight, italic, |face| {
        f64::from(face.units_per_em())
    });
    UNITS.with(|cache| cache.borrow_mut().insert(key, units));
    units
}

fn paint_text(text: &TextCmd, to_canvas: Affine, window: &mut Window) {
    for fill in text_fills(text, window) {
        paint(&fill, to_canvas, window);
    }
}

/// The glyphs and decorations of `text` as filled outlines in the item's coordinates,
/// one [`Cmd::Fill`] per color.
pub fn text_fills(text: &TextCmd, window: &mut Window) -> Vec<Cmd> {
    let content = &text.styled.text;
    if content.is_empty() {
        return Vec::new();
    }
    let size = text.font.pixel_size;
    let line_height = text.font.line_height();
    let mut base_font = window.text_style().font();
    if let Some(family) = text
        .font
        .family
        .clone()
        .map(SharedString::from)
        .or_else(crate::render::scene_font_family)
    {
        base_font.family = family;
    }
    base_font.weight = if text.font.bold && text.weight < 600 {
        FontWeight::BOLD
    } else {
        FontWeight(f32::from(text.weight))
    };
    if text.font.italic {
        base_font.style = FontStyle::Italic;
    }
    // Runs: plain stretches in the item's font, styled spans in theirs.
    let mut runs = Vec::new();
    let mut colors = Vec::new();
    let mut at = 0;
    let push = |runs: &mut Vec<TextRun>,
                colors: &mut Vec<(std::ops::Range<usize>, Rgba)>,
                range: std::ops::Range<usize>,
                style: Option<&scene::rich_text::SpanStyle>| {
        if range.is_empty() {
            return;
        }
        let mut font = base_font.clone();
        let mut color = text.color;
        if let Some(style) = style {
            if let Some(bold) = style.bold {
                font.weight = if bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                };
            }
            if let Some(italic) = style.italic {
                font.style = if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                };
            }
            if let Some(c) = style.color {
                color = Rgba {
                    a: text.color.a,
                    ..c
                };
            }
        }
        runs.push(TextRun {
            len: range.len(),
            font,
            color: hsla(color),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
        colors.push((range, color));
    };
    for span in &text.styled.spans {
        push(&mut runs, &mut colors, at..span.range.start, None);
        push(
            &mut runs,
            &mut colors,
            span.range.clone(),
            Some(&span.style),
        );
        at = span.range.end;
    }
    push(&mut runs, &mut colors, at..content.len(), None);

    let wrap = text.wrap.then(|| px(text.size.x as f32));
    let Ok(lines) = window.text_system().shape_text(
        SharedString::from(content.clone()),
        px(size as f32),
        &runs,
        wrap,
        None,
    ) else {
        return Vec::new();
    };
    // Visual lines: each paragraph split at its wrap boundaries.
    struct Visual {
        glyphs: Vec<(gpui::FontId, u32, f64, usize)>,
        width: f64,
        ascent: f64,
        descent: f64,
    }
    let mut visual = Vec::new();
    for line in lines.iter() {
        let layout = &line.unwrapped_layout;
        let mut boundaries = line.wrap_boundaries.iter().peekable();
        let mut current = Visual {
            glyphs: Vec::new(),
            width: 0.,
            ascent: f64::from(layout.ascent.as_f32()),
            descent: f64::from(layout.descent.as_f32()),
        };
        let mut start_x = 0.;
        for (run_ix, run) in layout.runs.iter().enumerate() {
            for (glyph_ix, g) in run.glyphs.iter().enumerate() {
                let x = f64::from(g.position.x.as_f32());
                if boundaries
                    .peek()
                    .is_some_and(|b| b.run_ix == run_ix && b.glyph_ix == glyph_ix)
                {
                    boundaries.next();
                    current.width = x - start_x;
                    let next = Visual {
                        glyphs: Vec::new(),
                        width: 0.,
                        ascent: current.ascent,
                        descent: current.descent,
                    };
                    visual.push(std::mem::replace(&mut current, next));
                    start_x = x;
                }
                current
                    .glyphs
                    .push((run.font_id, g.id.0, x - start_x, g.index));
            }
        }
        current.width = f64::from(layout.width.as_f32()) - start_x;
        visual.push(current);
    }
    let count = visual.len() as f64;
    let top = match text.v_align.as_str() {
        "AlignVCenter" => (text.size.y - count * line_height) / 2.,
        "AlignBottom" => text.size.y - count * line_height,
        _ => 0.,
    };
    let mut by_color: Vec<(Rgba, Vec<Contour>)> = Vec::new();
    let mut decorations = Vec::new();
    for (i, line) in visual.iter().enumerate() {
        let left = match text.h_align.as_str() {
            "AlignHCenter" => (text.size.x - line.width) / 2.,
            "AlignRight" => text.size.x - line.width,
            _ => 0.,
        };
        let line_top = top + i as f64 * line_height;
        let baseline = line_top + (line_height - (line.ascent + line.descent)) / 2. + line.ascent;
        for &(font_id, glyph_id, x, index) in &line.glyphs {
            let Some(font) = window.text_system().get_font_for_id(font_id) else {
                continue;
            };
            let family = gpui::font_name_with_fallbacks(&font.family, "IBM Plex Sans").to_string();
            let weight = font.weight.0.round() as u16;
            let italic = font.style != FontStyle::Normal;
            let (Some(contours), Some(upem)) = (
                glyph(&family, weight, italic, glyph_id),
                units_per_em(&family, weight, italic),
            ) else {
                continue;
            };
            let k = size / upem;
            let color = colors
                .iter()
                .find(|(range, _)| range.contains(&index))
                .map_or(text.color, |(_, c)| *c);
            let outlines = match by_color.iter_mut().find(|(c, _)| *c == color) {
                Some((_, b)) => b,
                None => {
                    by_color.push((color, Vec::new()));
                    &mut by_color.last_mut().expect("just pushed").1
                }
            };
            for contour in contours.iter() {
                let placed = Contour {
                    points: contour
                        .points
                        .iter()
                        .map(|(gx, gy)| (left + x + gx * k, baseline - gy * k))
                        .collect(),
                    closed: true,
                };
                outlines.push(placed);
            }
        }
        let thickness = (size / 14.).max(1.);
        if text.underline {
            decorations.push((left, baseline + thickness * 1.5, line.width, thickness));
        }
        if text.strikeout {
            decorations.push((left, baseline - line.ascent * 0.3, line.width, thickness));
        }
    }
    let mut out: Vec<Cmd> = by_color
        .into_iter()
        .map(|(color, contours)| Cmd::Fill {
            contours,
            color,
            at: text.at,
            nonzero: true,
        })
        .collect();
    if !decorations.is_empty() {
        out.push(Cmd::Fill {
            contours: decorations
                .into_iter()
                .map(|(x, y, w, h)| Contour {
                    points: vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
                    closed: true,
                })
                .collect(),
            color: text.color,
            at: text.at,
            nonzero: true,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn items_turn_clockwise_around_their_pivot() {
        // A 100x50 item at (10, 20) turned 90° around its center.
        let size = Vec2 { x: 100., y: 50. };
        let at = item_transform(Vec2 { x: 10., y: 20. }, 90., pivot("", size));
        // The center stays put; the top left corner swings to the top right.
        assert!(close(at.apply((50., 25.)), (60., 45.)));
        assert!(close(at.apply((0., 0.)), (85., -5.)));
        // Around the top left instead, the corner is the fixed point.
        let at = item_transform(Vec2 { x: 10., y: 20. }, 90., pivot("Item.TopLeft", size));
        assert!(close(at.apply((0., 0.)), (10., 20.)));
        assert!(close(at.apply((100., 0.)), (10., 120.)));
    }

    #[test]
    fn turned_boxes_are_picked_by_their_quad() {
        use crate::render::ItemBox;
        let rect = scene::Rect {
            origin: Vec2 { x: 0., y: 0. },
            size: Vec2 { x: 100., y: 20. },
        };
        let turn = item_transform(Vec2::default(), 90., (50., 10.));
        let b = ItemBox {
            id: ItemId::from_qml_id("box"),
            rect,
            local: Vec2::default(),
            clip: None,
            quad: Some([(0., 0.), (100., 0.), (100., 20.), (0., 20.)].map(|p| turn.apply(p))),
        };
        // Turned upright around its center, it covers x 40..60 and y -40..60.
        assert!(b.contains((50., -30.)));
        assert!(!b.contains((90., 10.)), "where it lay before turning");
    }

    #[test]
    fn affine_maps_compose_and_invert() {
        let a = Affine::rotate(30.)
            .then(Affine::translate(5., 7.))
            .then(Affine::scale(2.));
        let p = (3., -4.);
        let back = a.inverse().unwrap().apply(a.apply(p));
        assert!(close(back, p));
        assert!((a.length_scale() - 2.).abs() < 1e-9);
    }

    #[test]
    fn rasterized_gradients_follow_the_turn() {
        // A 10x10 square with a vertical red-to-blue gradient, turned 90°: red at the
        // right, blue at the left.
        let square = rect_contour(10., 10., 0., 0.);
        let fill = Raster::Gradient {
            geometry: GradientGeometry::Plain { horizontal: false },
            stops: vec![(0., Rgba::rgb(0xff0000)), (1., Rgba::rgb(0x0000ff))],
            size: Vec2 { x: 10., y: 10. },
        };
        let map = item_transform(Vec2::default(), 90., (5., 5.));
        let (bytes, (x, y, w, h)) = rasterize(&[square], &fill, 1., map).unwrap();
        assert_eq!((x, y, w, h), (0., 0., 10., 10.));
        let px = |col: usize, row: usize| {
            let i = (row * 10 + col) * 4;
            (bytes[i + 2], bytes[i])
        };
        let (r, b) = px(9, 5);
        assert!(r > 200 && b < 50, "right is red: {r} {b}");
        let (r, b) = px(0, 5);
        assert!(b > 200 && r < 50, "left is blue: {r} {b}");
    }
}
