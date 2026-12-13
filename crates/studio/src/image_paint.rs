//! Images on the canvas as Qt draws them: every `fillMode` with its alignment, `mirror`
//! and `sourceSize` for Image and AnimatedImage, and BorderImage's nine slices with their
//! tile modes. The layout math is plain functions; painting places the whole picture
//! scaled and clipped, so each slice or tile is one draw of the same texture.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{canvas, prelude::*, px, Bounds, Corners, IntoElement, Pixels, RenderImage};

/// A rectangle in item units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    fn intersect(&self, other: &Area) -> Option<Area> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let r = (self.x + self.w).min(other.x + other.w);
        let b = (self.y + self.h).min(other.y + other.h);
        (r > x && b > y).then(|| Area::new(x, y, r - x, b - y))
    }
}

/// One draw: the whole picture stretched over `image`, showing only `clip`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    pub image: Area,
    pub clip: Area,
}

/// The draw that shows source region `src` (in picture units) over `dest`.
fn slice(picture: (f64, f64), src: Area, dest: Area) -> Draw {
    let kx = dest.w / src.w;
    let ky = dest.h / src.h;
    Draw {
        image: Area::new(
            dest.x - src.x * kx,
            dest.y - src.y * ky,
            picture.0 * kx,
            picture.1 * ky,
        ),
        clip: dest,
    }
}

/// Where alignment `align` (`AlignLeft`, `AlignHCenter`, ...) puts `inner` within `outer`.
fn aligned(outer: f64, inner: f64, align: &str) -> f64 {
    match align {
        "AlignLeft" | "AlignTop" => 0.,
        "AlignRight" | "AlignBottom" => outer - inner,
        _ => (outer - inner) / 2.,
    }
}

/// Where tiles of length `tile` start so that one sits where `align` puts it.
fn tile_starts(outer: f64, tile: f64, align: &str) -> Vec<f64> {
    if tile <= 0. || outer <= 0. {
        return Vec::new();
    }
    let anchor = aligned(outer, tile, align);
    let first = anchor - (anchor / tile).ceil() * tile;
    let mut starts = Vec::new();
    let mut at = first;
    while at < outer && starts.len() < 4096 {
        starts.push(at);
        at += tile;
    }
    starts
}

/// The draws for an Image of `size` showing a picture of `natural` size.
pub fn image_draws(
    size: (f64, f64),
    natural: (f64, f64),
    fill: &str,
    h_align: &str,
    v_align: &str,
) -> Vec<Draw> {
    let (w, h) = size;
    let (nw, nh) = natural;
    if w <= 0. || h <= 0. || nw <= 0. || nh <= 0. {
        return Vec::new();
    }
    let item = Area::new(0., 0., w, h);
    let placed = |pw: f64, ph: f64| {
        let image = Area::new(aligned(w, pw, h_align), aligned(h, ph, v_align), pw, ph);
        Draw { image, clip: item }
    };
    let tiles = |tw: f64, th: f64, xs: Vec<f64>, ys: Vec<f64>| {
        let mut draws = Vec::new();
        for y in &ys {
            for x in &xs {
                let image = Area::new(*x, *y, tw, th);
                if let Some(clip) = image.intersect(&item) {
                    draws.push(Draw { image, clip });
                }
            }
        }
        draws
    };
    match fill {
        "PreserveAspectFit" => {
            let k = (w / nw).min(h / nh);
            vec![placed(nw * k, nh * k)]
        }
        "PreserveAspectCrop" => {
            let k = (w / nw).max(h / nh);
            vec![placed(nw * k, nh * k)]
        }
        "Pad" => vec![placed(nw, nh)],
        "Tile" => tiles(
            nw,
            nh,
            tile_starts(w, nw, h_align),
            tile_starts(h, nh, v_align),
        ),
        "TileVertically" => tiles(w, nh, vec![0.], tile_starts(h, nh, v_align)),
        "TileHorizontally" => tiles(nw, h, tile_starts(w, nw, h_align), vec![0.]),
        _ => vec![Draw {
            image: item,
            clip: item,
        }],
    }
}

/// Borders of a BorderImage, in picture units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Borders {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

/// Lengths of the middle pieces along one side: stretched, repeated from the start and
/// cut at the end, or repeated a whole number of times and squeezed to fit.
fn middle_pieces(target: f64, source: f64, mode: &str) -> Vec<(f64, f64, f64)> {
    // (start, length on target, length of source shown)
    if target <= 0. || source <= 0. {
        return Vec::new();
    }
    match mode {
        "Repeat" => {
            let mut pieces = Vec::new();
            let mut at = 0.;
            while at < target - 1e-9 && pieces.len() < 4096 {
                let len = source.min(target - at);
                pieces.push((at, len, len));
                at += source;
            }
            pieces
        }
        "Round" => {
            let n = (target / source).ceil().max(1.);
            let len = target / n;
            (0..n as usize)
                .map(|i| (i as f64 * len, len, source))
                .collect()
        }
        _ => vec![(0., target, source)],
    }
}

/// The draws for a BorderImage of `size` slicing a picture of `natural` size.
pub fn border_draws(
    size: (f64, f64),
    natural: (f64, f64),
    borders: Borders,
    h_mode: &str,
    v_mode: &str,
) -> Vec<Draw> {
    let (w, h) = size;
    let (nw, nh) = natural;
    if w <= 0. || h <= 0. || nw <= 0. || nh <= 0. {
        return Vec::new();
    }
    let clamp = |a: f64, b: f64, total: f64| {
        let (a, b) = (a.max(0.), b.max(0.));
        if a + b > total {
            let k = total / (a + b);
            (a * k, b * k)
        } else {
            (a, b)
        }
    };
    let (l, r) = clamp(borders.left, borders.right, nw);
    let (t, b) = clamp(borders.top, borders.bottom, nh);
    // Corners keep their size unless the item is too small for them.
    let (dl, dr) = clamp(l, r, w);
    let (dt, db) = clamp(t, b, h);
    let (smw, smh) = (nw - l - r, nh - t - b);
    let (dmw, dmh) = (w - dl - dr, h - dt - db);
    // Columns and rows: (target start, target length, source start, source length).
    let mut columns = vec![(0., dl, 0., l)];
    for (start, len, shown) in middle_pieces(dmw, smw, h_mode) {
        columns.push((dl + start, len, l, shown));
    }
    columns.push((w - dr, dr, nw - r, r));
    let mut rows = vec![(0., dt, 0., t)];
    for (start, len, shown) in middle_pieces(dmh, smh, v_mode) {
        rows.push((dt + start, len, t, shown));
    }
    rows.push((h - db, db, nh - b, b));
    let mut draws = Vec::new();
    for (ty, th, sy, sh) in &rows {
        for (tx, tw, sx, sw) in &columns {
            if *tw <= 0. || *th <= 0. || *sw <= 0. || *sh <= 0. {
                continue;
            }
            draws.push(slice(
                (nw, nh),
                Area::new(*sx, *sy, *sw, *sh),
                Area::new(*tx, *ty, *tw, *th),
            ));
        }
    }
    draws
}

/// The size an image shows at: its pixels, or `sourceSize` when set, keeping the aspect
/// ratio when only one side is.
pub fn natural_size(pixels: (f64, f64), source_size: Option<(f64, f64)>) -> (f64, f64) {
    let (pw, ph) = pixels;
    match source_size {
        Some((sw, sh)) if sw > 0. && sh > 0. => (sw, sh),
        Some((sw, _)) if sw > 0. && pw > 0. => (sw, ph * sw / pw),
        Some((_, sh)) if sh > 0. && ph > 0. => (pw * sh / ph, sh),
        _ => pixels,
    }
}

/// A decoded picture: every frame, plain and mirrored, and its size in pixels.
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub mirrored: Arc<RenderImage>,
    pub size: (f64, f64),
    /// How long each frame shows, in milliseconds.
    pub delays: Vec<f64>,
}

impl Picture {
    /// The frame showing `elapsed_ms` into the animation played at `speed`.
    pub fn frame_at(&self, elapsed_ms: f64, speed: f64) -> usize {
        frame_at(&self.delays, elapsed_ms * speed.max(0.))
    }
}

/// The frame of an animation with frame `delays` (in ms) that shows at `t` ms, looping.
pub fn frame_at(delays: &[f64], t: f64) -> usize {
    let total: f64 = delays.iter().map(|d| d.max(10.)).sum();
    if delays.len() < 2 || total <= 0. || !t.is_finite() {
        return 0;
    }
    let mut t = t.rem_euclid(total);
    for (i, delay) in delays.iter().enumerate() {
        let delay = delay.max(10.);
        if t < delay {
            return i;
        }
        t -= delay;
    }
    delays.len() - 1
}

/// When animations on the canvas started, so every animated image keeps time together.
pub fn animation_clock_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.
}

type Cached = (Option<SystemTime>, Option<Arc<Picture>>);

thread_local! {
    static PICTURES: RefCell<HashMap<PathBuf, Cached>> = RefCell::new(HashMap::new());
}

/// Whether the canvas draws this file itself; vector images go through GPUI's `img`.
pub fn is_raster(path: &Path) -> bool {
    !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

/// The picture at `path`, decoded once and again when the file changes.
pub fn picture(path: &Path) -> Option<Arc<Picture>> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some(found) = PICTURES.with(|cache| {
        cache
            .borrow()
            .get(path)
            .filter(|(at, _)| *at == modified)
            .map(|(_, picture)| picture.clone())
    }) {
        return found;
    }
    let decoded = decode(path).map(Arc::new);
    PICTURES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (modified, decoded.clone()));
    });
    decoded
}

fn decode(path: &Path) -> Option<Picture> {
    use image::AnimationDecoder;
    let bytes = std::fs::read(path).ok()?;
    let format = image::guess_format(&bytes).ok()?;
    let frames: Vec<image::Frame> = match format {
        image::ImageFormat::Gif => {
            image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
                .ok()?
                .into_frames()
                .collect_frames()
                .ok()?
        }
        _ => vec![image::Frame::new(
            image::load_from_memory_with_format(&bytes, format)
                .ok()?
                .into_rgba8(),
        )],
    };
    let first = frames.first()?;
    let size = (
        f64::from(first.buffer().width()),
        f64::from(first.buffer().height()),
    );
    // GPUI takes BGRA.
    let to_bgra = |frame: &image::Frame, mirror: bool| {
        let mut buffer = frame.buffer().clone();
        if mirror {
            image::imageops::flip_horizontal_in_place(&mut buffer);
        }
        for pixel in buffer.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        image::Frame::from_parts(buffer, frame.left(), frame.top(), frame.delay())
    };
    let plain: Vec<_> = frames.iter().map(|f| to_bgra(f, false)).collect();
    let mirrored: Vec<_> = frames.iter().map(|f| to_bgra(f, true)).collect();
    let delays = frames
        .iter()
        .map(|frame| {
            let (num, den) = frame.delay().numer_denom_ms();
            f64::from(num) / f64::from(den.max(1))
        })
        .collect();
    Some(Picture {
        delays,
        image: Arc::new(RenderImage::new(plain)),
        mirrored: Arc::new(RenderImage::new(mirrored)),
        size,
    })
}

/// How an image picks its frame: a fixed one, or playing at a speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Frame {
    Fixed(usize),
    Playing { speed: f64 },
}

/// Paints `draws` of `picture` at `frame`, mirrored if asked, in item units scaled by
/// `scale`. A playing animation asks for the next frame.
pub fn element(
    picture: Arc<Picture>,
    draws: Vec<Draw>,
    frame: Frame,
    mirror: bool,
    scale: f64,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let frame = match frame {
                Frame::Fixed(frame) => frame,
                Frame::Playing { speed } => {
                    if !cfg!(test) {
                        window.request_animation_frame();
                    }
                    picture.frame_at(animation_clock_ms(), speed)
                }
            };
            let data = if mirror {
                picture.mirrored.clone()
            } else {
                picture.image.clone()
            };
            let frame = frame.min(data.frame_count().saturating_sub(1));
            let to_bounds = |a: Area| Bounds {
                origin: gpui::point(
                    bounds.origin.x + px((a.x * scale) as f32),
                    bounds.origin.y + px((a.y * scale) as f32),
                ),
                size: gpui::size(px((a.w * scale) as f32), px((a.h * scale) as f32)),
            };
            for draw in &draws {
                let image = if mirror {
                    // The mirrored picture flips the item, so the draws flip too.
                    let w = bounds.size.width.as_f32() as f64 / scale;
                    to_bounds(Area {
                        x: w - draw.image.x - draw.image.w,
                        ..draw.image
                    })
                } else {
                    to_bounds(draw.image)
                };
                let clip = if mirror {
                    let w = bounds.size.width.as_f32() as f64 / scale;
                    to_bounds(Area {
                        x: w - draw.clip.x - draw.clip.w,
                        ..draw.clip
                    })
                } else {
                    to_bounds(draw.clip)
                };
                let _ =
                    window.paint_image(clip, image, Corners::default(), data.clone(), frame, false);
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn fit_crop_and_pad_follow_alignment() {
        let fit = image_draws((100., 60.), (40., 30.), "PreserveAspectFit", "", "");
        assert_eq!(fit[0].image, Area::new(10., 0., 80., 60.));
        let left = image_draws(
            (100., 60.),
            (40., 30.),
            "PreserveAspectFit",
            "AlignLeft",
            "",
        );
        assert_eq!(left[0].image.x, 0.);
        let crop = image_draws((100., 60.), (40., 30.), "PreserveAspectCrop", "", "");
        assert_eq!(crop[0].image, Area::new(0., -7.5, 100., 75.));
        assert_eq!(crop[0].clip, Area::new(0., 0., 100., 60.));
        let pad = image_draws((100., 60.), (40., 30.), "Pad", "AlignRight", "AlignBottom");
        assert_eq!(pad[0].image, Area::new(60., 30., 40., 30.));
        let stretch = image_draws((100., 60.), (40., 30.), "Stretch", "", "");
        assert_eq!(stretch[0].image, Area::new(0., 0., 100., 60.));
    }

    #[test]
    fn tiles_center_like_qt_unless_aligned() {
        // 100 wide with 40-unit tiles: centered, a tile sits at 30, so tiles start at -10.
        let tiles = image_draws((100., 70.), (40., 30.), "Tile", "", "");
        let xs: Vec<f64> = tiles.iter().map(|d| d.image.x).collect();
        assert_eq!(&xs[..3], &[-10., 30., 70.]);
        assert_eq!(tiles.len(), 9);
        assert_eq!(tiles[0].clip, Area::new(0., 0., 30., 20.));
        let top_left = image_draws((100., 70.), (40., 30.), "Tile", "AlignLeft", "AlignTop");
        assert_eq!(top_left[0].image, Area::new(0., 0., 40., 30.));
        let vertical = image_draws((100., 70.), (40., 30.), "TileVertically", "", "");
        assert!(vertical.iter().all(|d| d.image.w == 100.));
        assert_eq!(vertical[0].image.y, -10.);
        let horizontal = image_draws((100., 70.), (40., 30.), "TileHorizontally", "", "");
        assert!(horizontal.iter().all(|d| d.image.h == 70.));
    }

    #[test]
    fn nine_slices_keep_corners_and_tile_edges() {
        let borders = Borders {
            left: 10.,
            right: 10.,
            top: 10.,
            bottom: 10.,
        };
        let stretched = border_draws((130., 100.), (30., 30.), borders, "Stretch", "Stretch");
        assert_eq!(stretched.len(), 9);
        // Top-left corner: source (0,0,10,10) at its own size.
        assert_eq!(stretched[0].clip, Area::new(0., 0., 10., 10.));
        assert_eq!(stretched[0].image, Area::new(0., 0., 30., 30.));
        // Center: source (10,10,10,10) over (10,10,110,80).
        let center = stretched[4];
        assert_eq!(center.clip, Area::new(10., 10., 110., 80.));
        assert!(close(center.image.w, 330.) && close(center.image.x, -100.));

        // Repeat: 115 across in 10-unit tiles, the last cut to 5.
        let repeat = border_draws((135., 30.), (30., 30.), borders, "Repeat", "Stretch");
        let top: Vec<&Draw> = repeat.iter().filter(|d| d.clip.y == 0.).collect();
        assert_eq!(top.len(), 2 + 12);
        assert_eq!(top[12].clip.w, 5.);
        assert_eq!(top[1].clip, Area::new(10., 0., 10., 10.));

        // Round: 104 across becomes 11 tiles squeezed to fit, as Qt does.
        let round = border_draws((124., 30.), (30., 30.), borders, "Round", "Stretch");
        let top: Vec<&Draw> = round.iter().filter(|d| d.clip.y == 0.).collect();
        assert_eq!(top.len(), 2 + 11);
        assert!(close(top[1].clip.w, 104. / 11.));
    }

    #[test]
    fn animations_loop_through_their_frames() {
        let delays = [100., 200., 100.];
        assert_eq!(frame_at(&delays, 0.), 0);
        assert_eq!(frame_at(&delays, 150.), 1);
        assert_eq!(frame_at(&delays, 350.), 2);
        assert_eq!(frame_at(&delays, 450.), 0);
        assert_eq!(frame_at(&[100.], 450.), 0);
    }

    #[test]
    fn source_size_keeps_the_aspect_ratio() {
        assert_eq!(natural_size((40., 30.), None), (40., 30.));
        assert_eq!(natural_size((40., 30.), Some((80., 0.))), (80., 60.));
        assert_eq!(natural_size((40., 30.), Some((0., 15.))), (20., 15.));
        assert_eq!(natural_size((40., 30.), Some((10., 10.))), (10., 10.));
    }
}
