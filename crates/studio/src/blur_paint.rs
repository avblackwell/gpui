//! Blurred drawing on the canvas: a design effect's layer and background blurs, and a
//! `MultiEffect`'s blur and mask. GPUI cannot blur elements, so the item is drawn on the
//! CPU from the same [`Cmd`]s the rotated painter uses, blurred with a Gaussian (three
//! box passes), and shown as a picture. Pictures are cached by what they show.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{canvas, point, prelude::*, px, Bounds, Corners, Pixels, RenderImage, Window};
use scene::studio_shapes::Contour;
use scene::{Rgba, Vec2};

use crate::rotated_paint::{self as rp, Affine, Cmd};

/// Premultiplied RGBA pixels.
pub struct Pixmap {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 4]>,
}

impl Pixmap {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![[0.; 4]; width * height],
        }
    }

    /// Paints `color` over the pixels, each with the coverage `cover` gives it.
    fn fill(&mut self, cover: &[f32], color: Rgba) {
        for (pixel, c) in self.pixels.iter_mut().zip(cover) {
            let a = color.a * c.min(1.);
            if a > 0. {
                over(pixel, [color.r * a, color.g * a, color.b * a, a]);
            }
        }
    }

    #[cfg(test)]
    pub fn alpha(&self, x: usize, y: usize) -> f32 {
        self.pixels[y * self.width + x][3]
    }
}

fn over(dst: &mut [f32; 4], src: [f32; 4]) {
    let k = 1. - src[3];
    for i in 0..4 {
        dst[i] = src[i] + dst[i] * k;
    }
}

/// How much of each pixel the union of `contours` covers, from 0 to 1, with the
/// non-zero rule: overlapping outlines stay filled whatever their direction.
pub fn coverage_nonzero(contours: &[Contour], width: usize, height: usize) -> Vec<f32> {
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
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for row in 0..height {
        for sub in 0..ROWS {
            let y = row as f64 + (sub as f64 + 0.5) / ROWS as f64;
            crossings.clear();
            for &((x0, y0), (x1, y1)) in &edges {
                if (y0 > y) != (y1 > y) {
                    let x = x0 + (y - y0) * (x1 - x0) / (y1 - y0);
                    crossings.push((x, if y1 > y0 { 1 } else { -1 }));
                }
            }
            crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in crossings.windows(2) {
                winding += pair[0].1;
                if winding == 0 {
                    continue;
                }
                let (a, b) = (pair[0].0.max(0.), pair[1].0.min(width as f64));
                if b <= a {
                    continue;
                }
                let (first, last) = (a.floor() as usize, (b.ceil() as usize).min(width));
                for x in first..last {
                    let covered = (b.min(x as f64 + 1.) - a.max(x as f64)).max(0.);
                    out[row * width + x] += (covered / ROWS as f64) as f32;
                }
            }
        }
    }
    out
}

fn mapped(contours: &[Contour], map: Affine) -> Vec<Contour> {
    contours
        .iter()
        .map(|c| Contour {
            points: c.points.iter().map(|p| map.apply(*p)).collect(),
            closed: c.closed,
        })
        .collect()
}

/// A stroke's outline as one quad per segment, all turning the same way so that the
/// non-zero rule fills their union.
fn stroke_quads(contours: &[Contour], half: f64) -> Vec<Contour> {
    let mut quads = Vec::new();
    for contour in contours {
        let pts = &contour.points;
        let segments = if contour.closed {
            pts.len()
        } else {
            pts.len().saturating_sub(1)
        };
        for i in 0..segments {
            let (x0, y0) = pts[i];
            let (x1, y1) = pts[(i + 1) % pts.len()];
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0. {
                continue;
            }
            // Extend each segment by half the width, so corners close.
            let (ux, uy) = (dx / len * half, dy / len * half);
            let (nx, ny) = (-uy, ux);
            let (ax, ay) = (x0 - ux, y0 - uy);
            let (bx, by) = (x1 + ux, y1 + uy);
            quads.push(Contour {
                points: vec![
                    (ax + nx, ay + ny),
                    (bx + nx, by + ny),
                    (bx - nx, by - ny),
                    (ax - nx, ay - ny),
                ],
                closed: true,
            });
        }
    }
    quads
}

/// Draws `cmds` (with text already turned into outlines) mapped by `map` into `pixmap`.
pub fn composite(cmds: &[Cmd], map: Affine, pixmap: &mut Pixmap) {
    let (w, h) = (pixmap.width, pixmap.height);
    for cmd in cmds {
        match cmd {
            Cmd::Fill {
                contours,
                color,
                at,
                nonzero,
            } => {
                let shapes = mapped(contours, at.then(map));
                let cover = if *nonzero {
                    coverage_nonzero(&shapes, w, h)
                } else {
                    crate::shape_paint::coverage(&shapes, w, h)
                };
                pixmap.fill(&cover, *color);
            }
            Cmd::Stroke {
                contours,
                width,
                color,
                at,
                ..
            } => {
                let to = at.then(map);
                let half = width * to.length_scale() / 2.;
                let quads = stroke_quads(&mapped(contours, to), half);
                pixmap.fill(&coverage_nonzero(&quads, w, h), *color);
            }
            Cmd::Raster {
                contours,
                fill,
                opacity,
                at,
                ..
            } => {
                let Some((bytes, (x0, y0, rw, rh))) =
                    rp::rasterize(contours, fill, *opacity, at.then(map))
                else {
                    continue;
                };
                let (rw, rh) = (rw as usize, rh as usize);
                for row in 0..rh {
                    let y = y0 as i64 + row as i64;
                    if y < 0 || y >= h as i64 {
                        continue;
                    }
                    for col in 0..rw {
                        let x = x0 as i64 + col as i64;
                        if x < 0 || x >= w as i64 {
                            continue;
                        }
                        let i = (row * rw + col) * 4;
                        let a = f32::from(bytes[i + 3]) / 255.;
                        if a <= 0. {
                            continue;
                        }
                        let c = |b: u8| f32::from(b) / 255. * a;
                        let pixel = &mut pixmap.pixels[y as usize * w + x as usize];
                        over(pixel, [c(bytes[i + 2]), c(bytes[i + 1]), c(bytes[i]), a]);
                    }
                }
            }
            // Text is turned into outlines before compositing.
            Cmd::Text(_) => {}
        }
    }
}

/// Box sizes whose three passes approximate a Gaussian of `sigma` pixels.
fn box_sizes(sigma: f64) -> [usize; 3] {
    let ideal = (12. * sigma * sigma / 3. + 1.).sqrt();
    let mut lower = ideal.floor() as usize;
    if lower.is_multiple_of(2) {
        lower = lower.saturating_sub(1);
    }
    let lower = lower.max(1);
    let upper = lower + 2;
    let wl = lower as f64;
    let m = ((12. * sigma * sigma - 3. * wl * wl - 12. * wl - 9.) / (-4. * wl - 4.)).round();
    let mut out = [lower; 3];
    for (i, size) in out.iter_mut().enumerate() {
        if (i as f64) >= m {
            *size = upper;
        }
    }
    out
}

/// One box pass of `radius` along rows (`horizontal`) or columns.
fn box_pass(
    src: &[[f32; 4]],
    dst: &mut [[f32; 4]],
    w: usize,
    h: usize,
    r: usize,
    horizontal: bool,
) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| {
        if horizontal {
            line * w + i
        } else {
            i * w + line
        }
    };
    let k = 1. / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut sum = [0f32; 4];
        // Pixels outside are transparent.
        for i in 0..=r.min(len - 1) {
            let p = src[at(line, i)];
            for c in 0..4 {
                sum[c] += p[c];
            }
        }
        for i in 0..len {
            dst[at(line, i)] = sum.map(|v| v * k);
            if i + r + 1 < len {
                let p = src[at(line, i + r + 1)];
                for c in 0..4 {
                    sum[c] += p[c];
                }
            }
            if i >= r {
                let p = src[at(line, i - r)];
                for c in 0..4 {
                    sum[c] -= p[c];
                }
            }
        }
    }
}

/// Blurs the pixels with a Gaussian of `sigma` pixels.
pub fn blur(pixmap: &mut Pixmap, sigma: f64) {
    if sigma < 0.3 || pixmap.width == 0 || pixmap.height == 0 {
        return;
    }
    let (w, h) = (pixmap.width, pixmap.height);
    let mut scratch = vec![[0f32; 4]; w * h];
    for size in box_sizes(sigma) {
        let r = (size - 1) / 2;
        if r == 0 {
            continue;
        }
        box_pass(&pixmap.pixels, &mut scratch, w, h, r, true);
        box_pass(&scratch, &mut pixmap.pixels, w, h, r, false);
    }
}

/// The pixels as straight-alpha BGRA bytes.
pub fn bgra(pixmap: &Pixmap) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixmap.pixels.len() * 4);
    for p in &pixmap.pixels {
        let a = p[3].clamp(0., 1.);
        let un = |v: f32| {
            if a > 0. {
                ((v / a).clamp(0., 1.) * 255.).round() as u8
            } else {
                0
            }
        };
        out.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), (a * 255.).round() as u8]);
    }
    out
}

/// A mask's coverage: each pixel's alpha through Qt's threshold ramp, then inverted if
/// asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskRamp {
    pub min: f64,
    pub max: f64,
    pub inverted: bool,
}

impl MaskRamp {
    pub fn apply(&self, alpha: f32) -> f32 {
        let (lo, hi) = (self.min as f32, self.max as f32);
        let t = if hi > lo {
            ((alpha - lo) / (hi - lo)).clamp(0., 1.)
        } else if alpha >= lo {
            1.
        } else {
            0.
        };
        let t = t * t * (3. - 2. * t);
        if self.inverted {
            1. - t
        } else {
            t
        }
    }
}

/// What a blurred picture shows.
pub struct Blurred {
    /// The drawing, in the element's coordinates (scene units, origin at its top left).
    pub cmds: Vec<Cmd>,
    /// The Gaussian's sigma in scene units.
    pub sigma: f64,
    /// Shown only inside the element's box, with these corner radii, in scene units.
    pub clip: Option<f64>,
    /// A mask drawn over the element's box, and how its alpha keeps the drawing.
    pub mask: Option<(Vec<Cmd>, MaskRamp)>,
    /// MultiEffect's color adjustments, applied to every pixel.
    pub color: ColorAdjust,
}

/// MultiEffect's contrast, brightness, colorization and saturation, in Qt's order: the
/// luminance after brightness is used both to colorize and to saturate. Fitted to Qt's
/// rendering, exact to the 8-bit value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorAdjust {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub colorization: f32,
    /// The colorization color, straight RGB in 0..1.
    pub colorization_color: [f32; 3],
}

impl ColorAdjust {
    pub fn is_identity(&self) -> bool {
        self.brightness == 0.
            && self.contrast == 0.
            && self.saturation == 0.
            && self.colorization == 0.
    }

    /// Adjusts one premultiplied RGBA pixel.
    pub fn apply(&self, p: [f32; 4]) -> [f32; 4] {
        let a = p[3];
        if a <= 0. {
            return p;
        }
        let mut c = [p[0], p[1], p[2]];
        for v in &mut c {
            *v = (*v - 0.5 * a) * (1. + self.contrast) + 0.5 * a + self.brightness * a;
        }
        let gray = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        for (v, tint) in c.iter_mut().zip(self.colorization_color) {
            *v += (gray * tint - *v) * self.colorization;
            *v = gray + (*v - gray) * (1. + self.saturation);
        }
        [c[0].clamp(0., a), c[1].clamp(0., a), c[2].clamp(0., a), a]
    }
}

fn hash_f(h: &mut impl Hasher, v: f64) {
    v.to_bits().hash(h);
}

fn hash_affine(h: &mut impl Hasher, a: &Affine) {
    for v in [a.a, a.b, a.c, a.d, a.e, a.f] {
        hash_f(h, v);
    }
}

fn hash_contours(h: &mut impl Hasher, contours: &[Contour]) {
    for c in contours {
        c.closed.hash(h);
        for (x, y) in &c.points {
            hash_f(h, *x);
            hash_f(h, *y);
        }
    }
}

fn hash_color(h: &mut impl Hasher, c: &Rgba) {
    for v in [c.r, c.g, c.b, c.a] {
        v.to_bits().hash(h);
    }
}

/// A key for what `cmds` draw, cheap next to drawing them.
pub fn cmds_key(h: &mut impl Hasher, cmds: &[Cmd]) {
    for cmd in cmds {
        match cmd {
            Cmd::Fill {
                contours,
                color,
                at,
                nonzero,
            } => {
                0u8.hash(h);
                hash_contours(h, contours);
                hash_color(h, color);
                hash_affine(h, at);
                nonzero.hash(h);
            }
            Cmd::Stroke {
                contours,
                width,
                color,
                at,
                ..
            } => {
                1u8.hash(h);
                hash_contours(h, contours);
                hash_f(h, *width);
                hash_color(h, color);
                hash_affine(h, at);
            }
            Cmd::Raster {
                contours,
                opacity,
                at,
                key,
                ..
            } => {
                2u8.hash(h);
                hash_contours(h, contours);
                hash_f(h, *opacity);
                hash_affine(h, at);
                key.hash(h);
            }
            Cmd::Text(text) => {
                3u8.hash(h);
                text.styled.text.hash(h);
                for span in &text.styled.spans {
                    span.range.hash(h);
                    format!("{:?}", span.style).hash(h);
                }
                format!("{:?}", text.font).hash(h);
                text.weight.hash(h);
                hash_color(h, &text.color);
                hash_f(h, text.size.x);
                hash_f(h, text.size.y);
                text.h_align.hash(h);
                text.v_align.hash(h);
                (text.wrap, text.underline, text.strikeout).hash(h);
                hash_affine(h, &text.at);
            }
        }
    }
}

fn outlines(cmds: &[Cmd], window: &mut Window) -> Vec<Cmd> {
    let mut out = Vec::with_capacity(cmds.len());
    for cmd in cmds {
        match cmd {
            Cmd::Text(text) => out.extend(rp::text_fills(text, window)),
            other => out.push(other.clone()),
        }
    }
    out
}

/// The box `(x0, y0, x1, y1)` the drawing reaches, in the element's coordinates.
fn reach(cmds: &[Cmd]) -> Option<(f64, f64, f64, f64)> {
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut grow = |contours: &[Contour], at: &Affine, pad: f64| {
        for c in contours {
            for p in &c.points {
                let (x, y) = at.apply(*p);
                b = (
                    b.0.min(x - pad),
                    b.1.min(y - pad),
                    b.2.max(x + pad),
                    b.3.max(y + pad),
                );
            }
        }
    };
    for cmd in cmds {
        match cmd {
            Cmd::Fill { contours, at, .. } | Cmd::Raster { contours, at, .. } => {
                grow(contours, at, 0.)
            }
            Cmd::Stroke {
                contours,
                width,
                at,
                ..
            } => grow(contours, at, width * at.length_scale()),
            Cmd::Text(text) => {
                let (w, h) = (text.size.x, text.size.y);
                let corners = [Contour {
                    points: vec![(0., 0.), (w, 0.), (w, h), (0., h)],
                    closed: true,
                }];
                // Glyphs can overhang their box a little.
                grow(&corners, &text.at, text.font.pixel_size);
            }
        }
    }
    (b.2 > b.0 && b.3 > b.1).then_some(b)
}

/// The picture and its box `(x, y, w, h)` in device pixels from the element's origin.
type Picture = ((f64, f64, f64, f64), Arc<RenderImage>);

thread_local! {
    static PICTURES: RefCell<HashMap<u64, Picture>> = RefCell::new(HashMap::new());
}

/// Draws `blurred` in device pixels, `k` per scene unit, over a box of `size` scene units.
pub fn picture(blurred: &Blurred, size: Vec2, k: f64, window: &mut Window) -> Option<Picture> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cmds_key(&mut hasher, &blurred.cmds);
    hash_f(&mut hasher, blurred.sigma);
    hash_f(&mut hasher, k);
    hash_f(&mut hasher, size.x);
    hash_f(&mut hasher, size.y);
    blurred.clip.map(f64::to_bits).hash(&mut hasher);
    if let Some((mask, ramp)) = &blurred.mask {
        cmds_key(&mut hasher, mask);
        format!("{ramp:?}").hash(&mut hasher);
    }
    format!("{:?}", blurred.color).hash(&mut hasher);
    let key = hasher.finish();
    if let Some(found) = PICTURES.with(|cache| cache.borrow().get(&key).cloned()) {
        return Some(found);
    }
    let cmds = outlines(&blurred.cmds, window);
    let sigma = blurred.sigma * k;
    let margin = (3. * sigma).ceil();
    let (x0, y0, x1, y1) = match blurred.clip {
        Some(_) => (0., 0., size.x, size.y),
        None => reach(&cmds)?,
    };
    // The picture covers the drawing plus the blur's spread, in whole device pixels.
    let left = (x0 * k).floor() - margin;
    let top = (y0 * k).floor() - margin;
    let width = ((x1 * k).ceil() + margin - left).max(1.) as usize;
    let height = ((y1 * k).ceil() + margin - top).max(1.) as usize;
    if width * height > 4096 * 4096 {
        return None;
    }
    let map = Affine::scale(k).then(Affine::translate(-left, -top));
    let mut pixmap = Pixmap::new(width, height);
    composite(&cmds, map, &mut pixmap);
    if !blurred.color.is_identity() {
        for pixel in &mut pixmap.pixels {
            *pixel = blurred.color.apply(*pixel);
        }
    }
    blur(&mut pixmap, sigma);
    if let Some((mask_cmds, ramp)) = &blurred.mask {
        let mask_cmds = outlines(mask_cmds, window);
        let mut mask = Pixmap::new(width, height);
        composite(&mask_cmds, map, &mut mask);
        for (pixel, m) in pixmap.pixels.iter_mut().zip(&mask.pixels) {
            let keep = ramp.apply(m[3]);
            *pixel = pixel.map(|v| v * keep);
        }
    }
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, bgra(&pixmap))?;
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
    let picture = ((left, top, width as f64, height as f64), image);
    let evicted: Vec<Arc<RenderImage>> = PICTURES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let evicted = if cache.len() >= 16 {
            cache.drain().map(|(_, (_, image))| image).collect()
        } else {
            Vec::new()
        };
        cache.insert(key, picture.clone());
        evicted
    });
    for old in evicted {
        let _ = window.drop_image(old);
    }
    Some(picture)
}

/// An element that shows `blurred` over a box of `size` scene units drawn `scale` pixels
/// per unit. It fills its parent.
pub fn element(blurred: Blurred, size: Vec2, scale: f64) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let dpr = f64::from(window.scale_factor());
            let Some(((x, y, w, h), image)) = picture(&blurred, size, scale * dpr, window) else {
                return;
            };
            let at = |v: f64| px((v / dpr) as f32);
            let image_bounds = Bounds {
                origin: point(bounds.origin.x + at(x), bounds.origin.y + at(y)),
                size: gpui::size(at(w), at(h)),
            };
            let (clip, corners) = match blurred.clip {
                Some(radius) => (bounds, Corners::all(px((radius * scale) as f32))),
                None => (image_bounds, Corners::default()),
            };
            let _ = window.paint_image(clip, image_bounds, corners, image, 0, false);
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, s: f64) -> Contour {
        Contour {
            points: vec![(x, y), (x + s, y), (x + s, y + s), (x, y + s)],
            closed: true,
        }
    }

    #[test]
    fn color_adjustments_match_qt() {
        // Pixel values read from Qt's MultiEffect over a #41cd52 rectangle.
        let red = [0xeb as f32 / 255., 0x57 as f32 / 255., 0x57 as f32 / 255.];
        let src = [65. / 255., 205. / 255., 82. / 255., 1.];
        let check = |adjust: ColorAdjust, want: [u8; 3]| {
            let got = adjust.apply(src);
            let got = [0, 1, 2].map(|i| (got[i] * 255.).round() as u8);
            for i in 0..3 {
                assert!(
                    got[i].abs_diff(want[i]) <= 1,
                    "{adjust:?}: {got:?} vs {want:?}"
                );
            }
        };
        let base = ColorAdjust::default();
        check(
            ColorAdjust {
                brightness: 0.3,
                ..base
            },
            [142, 255, 159],
        );
        check(
            ColorAdjust {
                contrast: -0.5,
                ..base
            },
            [96, 166, 105],
        );
        check(
            ColorAdjust {
                saturation: 0.5,
                ..base
            },
            [23, 233, 48],
        );
        let tint = ColorAdjust {
            colorization: 0.5,
            colorization_color: red,
            ..base
        };
        check(tint, [101, 128, 66]);
        check(
            ColorAdjust {
                saturation: -0.5,
                ..tint
            },
            [125, 139, 108],
        );
        check(
            ColorAdjust {
                brightness: 0.3,
                ..tint
            },
            [175, 179, 118],
        );
        check(
            ColorAdjust {
                brightness: 0.3,
                contrast: 0.5,
                saturation: -0.5,
                ..tint
            },
            [200, 218, 172],
        );
        check(
            ColorAdjust {
                brightness: -0.2,
                contrast: 0.3,
                ..base
            },
            [0, 177, 17],
        );
    }

    #[test]
    fn nonzero_keeps_overlaps_filled() {
        let a = square(0., 0., 4.);
        let b = square(2., 0., 4.);
        let cover = coverage_nonzero(&[a.clone(), b.clone()], 6, 4);
        assert!(cover.iter().all(|c| (*c - 1.).abs() < 1e-6), "{cover:?}");
        let even_odd = crate::shape_paint::coverage(&[a, b], 6, 4);
        assert!(even_odd[2] < 0.01, "even-odd leaves the overlap empty");
    }

    #[test]
    fn blur_spreads_and_keeps_total_alpha() {
        let mut pixmap = Pixmap::new(41, 41);
        pixmap.pixels[20 * 41 + 20] = [1., 0., 0., 1.];
        blur(&mut pixmap, 3.);
        let total: f32 = pixmap.pixels.iter().map(|p| p[3]).sum();
        assert!((total - 1.).abs() < 0.01, "{total}");
        // Symmetric, highest in the middle, and spread about 3 pixels.
        let at = |x: usize, y: usize| pixmap.alpha(x, y);
        assert!(at(20, 20) > at(23, 20) && at(23, 20) > at(27, 20));
        assert!((at(17, 20) - at(23, 20)).abs() < 1e-6);
        assert!((at(20, 17) - at(20, 23)).abs() < 1e-6);
        assert!(at(30, 20) < 1e-3);
        // Box sizes for sigma 3 average to a variance of about 9.
        let variance: f64 = box_sizes(3.)
            .iter()
            .map(|n| ((n * n - 1) as f64) / 12.)
            .sum();
        assert!((variance - 9.).abs() < 1.5, "{variance}");
    }

    #[test]
    fn a_composited_square_blurs_into_a_soft_edge() {
        let cmds = vec![Cmd::Fill {
            contours: vec![square(10., 10., 20.)],
            color: Rgba::rgb(0x0000ff),
            at: Affine::translate(0., 0.),
            nonzero: false,
        }];
        let mut pixmap = Pixmap::new(40, 40);
        composite(&cmds, Affine::scale(1.), &mut pixmap);
        assert_eq!(pixmap.alpha(20, 20), 1.);
        assert_eq!(pixmap.alpha(5, 20), 0.);
        blur(&mut pixmap, 2.);
        // The edge falls off smoothly: half way at the edge (between pixels 9 and 10),
        // full inside, none far out.
        let edge = (pixmap.alpha(9, 20) + pixmap.alpha(10, 20)) / 2.;
        assert!((edge - 0.5).abs() < 0.05, "{edge}");
        assert!(pixmap.alpha(9, 20) < 0.5 && pixmap.alpha(10, 20) > 0.5);
        assert!(pixmap.alpha(20, 20) > 0.99);
        assert!(pixmap.alpha(2, 20) < 0.01);
        let bytes = bgra(&pixmap);
        let i = (20 * 40 + 20) * 4;
        assert_eq!(&bytes[i..i + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn strokes_cover_their_width() {
        let cmds = vec![Cmd::Stroke {
            contours: vec![Contour {
                points: vec![(5., 10.), (35., 10.)],
                closed: false,
            }],
            width: 4.,
            color: Rgba::rgb(0xffffff),
            dash: None,
            at: Affine::scale(1.),
        }];
        let mut pixmap = Pixmap::new(40, 20);
        composite(&cmds, Affine::scale(1.), &mut pixmap);
        assert!(pixmap.alpha(20, 9) > 0.99 && pixmap.alpha(20, 11) > 0.99);
        assert_eq!(pixmap.alpha(20, 14), 0.);
    }

    #[test]
    fn the_mask_ramp_is_smooth_and_inverts() {
        let ramp = MaskRamp {
            min: 0.,
            max: 1.,
            inverted: false,
        };
        assert_eq!(ramp.apply(0.), 0.);
        assert_eq!(ramp.apply(1.), 1.);
        assert!((ramp.apply(0.5) - 0.5).abs() < 1e-6);
        let inverted = MaskRamp {
            inverted: true,
            ..ramp
        };
        assert_eq!(inverted.apply(1.), 0.);
    }
}
