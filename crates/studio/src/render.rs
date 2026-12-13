//! Draws a scene as GPUI elements, the way QtQuick would show it.
//!
//! Every item becomes an absolutely positioned `div` inside its parent's, so opacity,
//! visibility and clipping apply to whole subtrees as in Qt. Values come from a
//! [`scene::Evaluator`], so bindings, anchors and layouts are applied.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{
    div, img, prelude::*, px, rgb, AnyElement, Div, FontStyle, FontWeight, HighlightStyle, Hsla,
    ObjectFit, Pixels, SharedString, StrikethroughStyle, StyledText, TextAlign, TextRun,
    UnderlineStyle, WindowTextSystem,
};
use scene::eval::{Font, TextMeasure};
use scene::{Evaluator, ItemId, Rect, Rgba, Vec2};

thread_local! {
    /// How long each list's and grid's content is along the way it scrolls, from the
    /// last time it was drawn: what Play mode scrolls it within.
    static VIEW_EXTENTS: std::cell::RefCell<std::collections::HashMap<ItemId, f64>> =
        Default::default();
}

/// How long the content of the list or grid `id` was when last drawn.
pub fn view_extent(id: ItemId) -> Option<f64> {
    VIEW_EXTENTS.with(|extents| extents.borrow().get(&id).copied())
}

/// An item's box in scene coordinates (relative to the root's top-left), with the clip
/// its ancestors apply. Used for hit testing and selection outlines.
#[derive(Clone, Copy, Debug)]
pub struct ItemBox {
    pub id: ItemId,
    pub rect: Rect,
    /// The item's `x` and `y` in its parent, as evaluated.
    pub local: Vec2,
    /// `(left, top, right, bottom)` of the visible area, if an ancestor clips.
    pub clip: Option<(f64, f64, f64, f64)>,
    /// The item's corners, clockwise from the top left, when it or an ancestor is
    /// rotated.
    pub quad: Option<[(f64, f64); 4]>,
}

impl ItemBox {
    /// The item's corners on the canvas, clockwise from the top left.
    pub fn corners(&self) -> [(f64, f64); 4] {
        self.quad.unwrap_or_else(|| {
            let r = &self.rect;
            let (l, t) = (r.origin.x, r.origin.y);
            let (rr, b) = (l + r.size.x, t + r.size.y);
            [(l, t), (rr, t), (rr, b), (l, b)]
        })
    }

    pub fn contains(&self, p: (f64, f64)) -> bool {
        let r = &self.rect;
        let inside = match &self.quad {
            // Inside a convex quad: on the same side of every edge.
            Some(q) => {
                let side = |i: usize| {
                    let (a, b) = (q[i], q[(i + 1) % 4]);
                    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
                };
                let s: Vec<f64> = (0..4).map(side).collect();
                s.iter().all(|v| *v >= 0.) || s.iter().all(|v| *v <= 0.)
            }
            None => {
                p.0 >= r.origin.x
                    && p.0 < r.origin.x + r.size.x
                    && p.1 >= r.origin.y
                    && p.1 < r.origin.y + r.size.y
            }
        };
        inside
            && self.clip.is_none_or(|(left, top, right, bottom)| {
                p.0 >= left && p.0 < right && p.1 >= top && p.1 < bottom
            })
    }
}

pub fn hsla(c: Rgba) -> Hsla {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

/// Measures text with the window's text system, so implicit sizes match what is drawn.
pub struct GpuiMeasure<'a> {
    pub text_system: &'a WindowTextSystem,
    /// The default font, for Text items that set no family.
    pub default_font: gpui::Font,
    /// The open file's folder, where Image sources are found.
    pub base_dir: Option<PathBuf>,
}

/// The family Qt draws text in when an item sets none: on Linux, fontconfig's
/// `sans-serif`, which Qt uses too. `None` keeps the editor's own font.
pub fn scene_font_family() -> Option<SharedString> {
    static FAMILY: std::sync::OnceLock<Option<SharedString>> = std::sync::OnceLock::new();
    FAMILY
        .get_or_init(|| {
            if cfg!(test) || !cfg!(target_os = "linux") {
                return None;
            }
            let out = std::process::Command::new("fc-match")
                .args(["-f", "%{family[0]}", "sans-serif"])
                .output()
                .ok()?;
            let family = String::from_utf8(out.stdout).ok()?.trim().to_string();
            (out.status.success() && !family.is_empty()).then(|| family.into())
        })
        .clone()
}

impl GpuiMeasure<'_> {
    fn font(&self, font: &Font) -> gpui::Font {
        let mut out = self.default_font.clone();
        if let Some(family) = font
            .family
            .clone()
            .map(SharedString::from)
            .or_else(scene_font_family)
        {
            out.family = family;
        }
        if font.bold {
            out.weight = FontWeight::BOLD;
        }
        if font.italic {
            out.style = FontStyle::Italic;
        }
        out
    }
}

impl TextMeasure for GpuiMeasure<'_> {
    fn image_size(&self, source: &str) -> Option<Vec2> {
        let path = find_image(self.base_dir.as_deref(), source)?;
        let size = imagesize::size(path).ok()?;
        Some(Vec2 {
            x: size.width as f64,
            y: size.height as f64,
        })
    }

    fn call_script(&self, file: &str, function: &str, args: &[scene::Value]) -> Option<scene::Value> {
        let file = file.trim_start_matches("qrc:/").trim_start_matches("file://");
        crate::scripts::call(&self.base_dir.as_deref()?.join(file), function, args)
    }

    fn measure(&self, text: &str, font: &Font, wrap_width: Option<f64>) -> Vec2 {
        let line_height = font.line_height();
        if text.is_empty() {
            return Vec2 {
                x: 0.,
                y: line_height,
            };
        }
        let run = TextRun {
            len: text.len(),
            font: self.font(font),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let lines = self.text_system.shape_text(
            SharedString::from(text.to_string()),
            px(font.pixel_size as f32),
            &[run],
            wrap_width.map(|w| px(w as f32)),
            None,
        );
        let Ok(lines) = lines else {
            return Vec2 {
                x: 0.,
                y: line_height,
            };
        };
        let mut size = Vec2::default();
        for line in &lines {
            let line_size = line.size(px(line_height as f32));
            size.x = size.x.max(f64::from(f32::from(line_size.width)));
            size.y += f64::from(f32::from(line_size.height));
        }
        Vec2 {
            x: size.x.ceil(),
            y: size.y,
        }
    }
}

/// Builds the element tree for the scene and records each visible item's box, in paint
/// order, into `boxes`.
pub struct SceneRenderer<'a> {
    pub eval: &'a Evaluator<'a>,
    /// The folder of the open file, for relative image sources.
    pub base_dir: Option<PathBuf>,
    pub boxes: Vec<ItemBox>,
    /// The canvas zoom: scene units are drawn this many pixels wide. Boxes stay in scene
    /// units.
    pub scale: f64,
    /// Items left off the canvas, with their children.
    pub hidden: HashSet<ItemId>,
    /// Items drawn without their own look, only as a frame for their children.
    pub bare: HashSet<ItemId>,
    /// An item drawn even though it is not visible: the source a 2D effect shows.
    pub force_visible: Option<ItemId>,
}

impl SceneRenderer<'_> {
    fn f(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }

    /// The root item's element, or `None` if the root is hidden.
    pub fn render_root(&mut self) -> Option<AnyElement> {
        let root = self.eval.document().root();
        self.render_item(root, Vec2::default(), None)
    }

    /// One item and its children drawn on their own, with the item's top left corner at
    /// the element's origin, clipped to the item. For previews of a single item.
    pub fn render_alone(&mut self, id: ItemId) -> Option<AnyElement> {
        let geometry = self.eval.geometry(id);
        let element = self.render_item(id, Vec2::default(), None)?;
        Some(
            div()
                .relative()
                .overflow_hidden()
                .w(self.f(geometry.size.x))
                .h(self.f(geometry.size.y))
                .child(
                    div()
                        .absolute()
                        .left(self.f(-geometry.origin.x))
                        .top(self.f(-geometry.origin.y))
                        .child(element),
                )
                .into_any_element(),
        )
    }

    fn render_item(
        &mut self,
        id: ItemId,
        parent_origin: Vec2,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> Option<AnyElement> {
        let eval = self.eval;
        if (!eval.visible(id) && self.force_visible != Some(id)) || self.hidden.contains(&id) {
            return None;
        }
        let geometry = eval.geometry(id);
        let scene_rect = Rect {
            origin: Vec2 {
                x: parent_origin.x + geometry.origin.x,
                y: parent_origin.y + geometry.origin.y,
            },
            size: geometry.size,
        };
        self.boxes.push(ItemBox {
            id,
            rect: scene_rect,
            local: geometry.origin,
            clip,
            quad: None,
        });
        let child_clip = if eval.bool(id, "clip").unwrap_or(false) {
            let (l, t) = (scene_rect.origin.x, scene_rect.origin.y);
            let (r, b) = (l + scene_rect.size.x, t + scene_rect.size.y);
            Some(match clip {
                Some((cl, ct, cr, cb)) => (l.max(cl), t.max(ct), r.min(cr), b.min(cb)),
                None => (l, t, r, b),
            })
        } else {
            clip
        };

        let opacity = eval.number(id, "opacity").unwrap_or(1.).clamp(0., 1.) as f32;
        // A rotated item, with everything in it, is drawn as turned vector paths.
        // So is a design effect's layer blur, which is then drawn blurred.
        let rotation = eval.number(id, "rotation").unwrap_or(0.);
        let effect = eval
            .document()
            .item(id)
            .and_then(|item| item.effect.clone());
        let layer_blur = effect
            .as_ref()
            .filter(|e| e.layer_blur_visible)
            .map_or(0., |e| e.layer_blur.max(0.));
        let turned = rotation
            .rem_euclid(360.)
            .min(360. - rotation.rem_euclid(360.))
            > 0.01;
        if turned || layer_blur > 0. {
            let rotation = if turned { rotation } else { 0. };
            return Some(
                self.render_rotated(id, geometry, scene_rect, rotation, child_clip, layer_blur),
            );
        }
        // A background blur draws the item behind, blurred, under this item's own look.
        let backdrop = effect
            .as_ref()
            .filter(|e| e.background_blur_visible && e.background_blur > 0.)
            .and_then(|e| self.backdrop(id, scene_rect, e));
        let base = div()
            .absolute()
            .left(self.f(if backdrop.is_some() {
                0.
            } else {
                geometry.origin.x
            }))
            .top(self.f(if backdrop.is_some() {
                0.
            } else {
                geometry.origin.y
            }))
            .w(self.f(geometry.size.x))
            .h(self.f(geometry.size.y))
            .when(opacity < 1., |el| el.opacity(opacity))
            .when_some(scene_font_family(), |el, family| el.font_family(family))
            .when(child_clip != clip, |el| el.overflow_hidden());
        let mut el = if self.bare.contains(&id) {
            base
        } else {
            self.decorate(id, base, geometry.size)
        };
        // Design effects: drop and inner shadows.
        if let Some(effect) = &effect {
            el.style().box_shadow = Some(
                effect
                    .shadows
                    .iter()
                    .filter(|shadow| shadow.visible)
                    .map(|shadow| gpui::BoxShadow {
                        color: hsla(shadow.color),
                        offset: gpui::point(self.f(shadow.offset_x), self.f(shadow.offset_y)),
                        blur_radius: self.f(shadow.blur),
                        spread_radius: self.f(shadow.spread),
                        inset: shadow.inner,
                    })
                    .collect(),
            );
        }
        // A scrolled Flickable shows its content moved by contentX and contentY.
        let offset = eval.content_offset(id);
        let content_origin = Vec2 {
            x: scene_rect.origin.x + offset.x,
            y: scene_rect.origin.y + offset.y,
        };
        // A project component's instance shows the component, under its own children.
        let mut children: Vec<AnyElement> = self
            .component_instance(id, geometry.size)
            .into_iter()
            .collect();
        children.extend(
            eval.paint_order(id)
                .into_iter()
                .filter_map(|child| self.render_item(child, content_origin, child_clip)),
        );
        children.extend(self.delegates(id, geometry.size));
        children.extend(self.effect_source(id, geometry.size));
        // A drawn border would push the children in, as a box's content sits inside its
        // border; in QML children are placed from the item's own corner.
        let border = if !self.bare.contains(&id)
            && eval
                .document()
                .item(id)
                .is_some_and(|i| i.type_name == "Rectangle")
        {
            eval.border_width(id)
        } else {
            0.
        };
        let offset = Vec2 {
            x: offset.x - border,
            y: offset.y - border,
        };
        // A control's own background and content item go under its children.
        let (background, content_item) = self.control_parts(id, geometry.size);
        let el = el.children(background).children(content_item);
        let el = if offset.x != 0. || offset.y != 0. {
            let content = div()
                .absolute()
                .left(self.f(offset.x))
                .top(self.f(offset.y))
                .size_full()
                .children(children);
            el.child(content)
        } else {
            el.children(children)
        };
        let el = el.children(self.bars(id, geometry.size));
        Some(match backdrop {
            Some(backdrop) => div()
                .absolute()
                .left(self.f(geometry.origin.x))
                .top(self.f(geometry.origin.y))
                .w(self.f(geometry.size.x))
                .h(self.f(geometry.size.y))
                .child(backdrop)
                .child(el)
                .into_any_element(),
            None => el.into_any_element(),
        })
    }

    /// The blurred view of a background blur's layer behind `id`, clipped to `id`'s box
    /// with its corners. The item itself is left out when it lies inside the layer.
    fn backdrop(
        &mut self,
        id: ItemId,
        scene_rect: Rect,
        effect: &scene::DesignEffect,
    ) -> Option<AnyElement> {
        let eval = self.eval;
        let doc = eval.document();
        let layer = doc.find_by_name(effect.background_layer.as_deref()?)?.id;
        if doc.is_ancestor_or_self(id, layer) {
            return None;
        }
        let behind = eval.scene_rect(layer);
        let at = crate::rotated_paint::item_transform(
            Vec2 {
                x: behind.origin.x - scene_rect.origin.x,
                y: behind.origin.y - scene_rect.origin.y,
            },
            0.,
            (0., 0.),
        );
        let newly_hidden = self.hidden.insert(id);
        let mut cmds = Vec::new();
        crate::rotated_paint::collect(self, layer, at, 1., &mut cmds);
        if newly_hidden {
            self.hidden.remove(&id);
        }
        let radius = if doc.item(id)?.type_name == "Rectangle" {
            eval.number(id, "radius").unwrap_or(0.).max(0.)
        } else {
            0.
        };
        let blurred = crate::blur_paint::Blurred {
            cmds,
            sigma: effect.background_blur / 2.,
            clip: Some(radius),
            mask: None,
            color: Default::default(),
        };
        Some(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .child(crate::blur_paint::element(
                    blurred,
                    scene_rect.size,
                    self.scale,
                ))
                .into_any_element(),
        )
    }

    fn render_rotated(
        &mut self,
        id: ItemId,
        geometry: Rect,
        scene_rect: Rect,
        rotation: f64,
        child_clip: Option<(f64, f64, f64, f64)>,
        blur: f64,
    ) -> AnyElement {
        use crate::rotated_paint as rp;
        let eval = self.eval;
        let pivot = rp::pivot(
            &eval.enum_name(id, "transformOrigin").unwrap_or_default(),
            geometry.size,
        );
        // The element sits at the item's unturned place; the paint turns around the pivot.
        let at = rp::item_transform(Vec2::default(), rotation, pivot);
        let mut cmds = Vec::new();
        rp::collect(self, id, at, 1., &mut cmds);
        // Children still record their boxes, for picking and outlines, turned with it.
        let first_box = self.boxes.len().saturating_sub(1);
        let offset = eval.content_offset(id);
        let content_origin = Vec2 {
            x: scene_rect.origin.x + offset.x,
            y: scene_rect.origin.y + offset.y,
        };
        for child in eval.paint_order(id) {
            let _ = self.render_item(child, content_origin, child_clip);
        }
        let turn = rp::item_transform(Vec2::default(), rotation, pivot).then(
            rp::Affine::translate(scene_rect.origin.x, scene_rect.origin.y),
        );
        let unturn = rp::Affine::translate(-scene_rect.origin.x, -scene_rect.origin.y);
        if rotation != 0. {
            for b in &mut self.boxes[first_box..] {
                b.quad = Some(b.corners().map(|p| unturn.then(turn).apply(p)));
                // Clips are axis-aligned; a turned item is picked by its quad alone.
                b.clip = None;
            }
        }
        let paint = if blur > 0. {
            let blurred = crate::blur_paint::Blurred {
                cmds,
                sigma: blur / 2.,
                clip: None,
                mask: None,
                color: Default::default(),
            };
            crate::blur_paint::element(blurred, geometry.size, self.scale).into_any_element()
        } else {
            rp::element(cmds, self.scale).into_any_element()
        };
        div()
            .absolute()
            .left(self.f(geometry.origin.x))
            .top(self.f(geometry.origin.y))
            .w(self.f(geometry.size.x))
            .h(self.f(geometry.size.y))
            .child(paint)
            .into_any_element()
    }

    /// What a 2D effect draws: its source item, with the shadow or glow, colorization and
    /// brightness the canvas can show. Blur and masks show in Live Preview only.
    fn effect_source(&self, id: ItemId, size: Vec2) -> Option<AnyElement> {
        let eval = self.eval;
        let doc = eval.document();
        let info = doc.types().get(&doc.item(id)?.type_name)?;
        if !scene::multi_effect::is_effect_type(info) {
            return None;
        }
        let scene::Value::Item(source) = eval.value(id, "source") else {
            return None;
        };
        // An effect inside its own source would draw itself forever.
        if doc.is_ancestor_or_self(source, id) {
            return None;
        }
        let mut sub = SceneRenderer {
            eval,
            base_dir: self.base_dir.clone(),
            boxes: Vec::new(),
            scale: self.scale,
            hidden: self.hidden.clone(),
            bare: HashSet::new(),
            force_visible: Some(source),
        };
        let element = sub.render_item(source, Vec2::default(), None)?;
        let source_geometry = eval.geometry(source);
        let flag = |prop: &str| eval.bool(id, prop).unwrap_or(false);
        let num = |prop: &str, default: f64| eval.number(id, prop).unwrap_or(default);
        // Blur and mask: the source drawn on the CPU, blurred, then kept where the mask is.
        let blur = if flag("blurEnabled") {
            num("blur", 0.).clamp(0., 1.)
                * num("blurMax", 32.).max(0.)
                * (1. + num("blurMultiplier", 0.).max(0.))
        } else {
            0.
        };
        let mask = match eval.value(id, "maskSource") {
            scene::Value::Item(mask) if flag("maskEnabled") && mask != id => {
                let mask_size = eval.geometry(mask).size;
                let stretch = crate::rotated_paint::Affine::scale(1.);
                let stretch = crate::rotated_paint::Affine {
                    a: if mask_size.x > 0. {
                        size.x / mask_size.x
                    } else {
                        1.
                    },
                    d: if mask_size.y > 0. {
                        size.y / mask_size.y
                    } else {
                        1.
                    },
                    ..stretch
                }
                // The drawing below is placed at the source's own position.
                .then(crate::rotated_paint::Affine::translate(
                    source_geometry.origin.x,
                    source_geometry.origin.y,
                ));
                let mut cmds = Vec::new();
                crate::rotated_paint::collect(&sub, mask, stretch, 1., &mut cmds);
                Some((
                    cmds,
                    crate::blur_paint::MaskRamp {
                        min: num("maskThresholdMin", 0.),
                        max: num("maskThresholdMax", 1.),
                        inverted: flag("maskInverted"),
                    },
                ))
            }
            _ => None,
        };
        let tint = eval
            .color(id, "colorizationColor")
            .unwrap_or(Rgba::rgb(0xff0000));
        let adjust = crate::blur_paint::ColorAdjust {
            brightness: num("brightness", 0.).clamp(-1., 1.) as f32,
            contrast: num("contrast", 0.).clamp(-1., 1.) as f32,
            saturation: num("saturation", 0.).clamp(-1., 1.) as f32,
            colorization: num("colorization", 0.).clamp(0., 1.) as f32,
            colorization_color: [tint.r, tint.g, tint.b],
        };
        let element = if blur > 0. || mask.is_some() || !adjust.is_identity() {
            let mut cmds = Vec::new();
            crate::rotated_paint::collect(
                &sub,
                source,
                crate::rotated_paint::Affine::translate(
                    source_geometry.origin.x,
                    source_geometry.origin.y,
                ),
                1.,
                &mut cmds,
            );
            // Qt's MultiEffect blur, built from mipmap levels, is softer than a Gaussian
            // of its radius: about a quarter of the radius as sigma, measured against Qt.
            let blurred = crate::blur_paint::Blurred {
                cmds,
                sigma: blur / 4.5,
                clip: None,
                mask,
                color: adjust,
            };
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(self.f(size.x))
                .h(self.f(size.y))
                .child(crate::blur_paint::element(blurred, size, self.scale))
                .into_any_element()
        } else {
            element
        };
        let radius = if doc.item(source)?.type_name == "Rectangle" {
            eval.number(source, "radius").unwrap_or(0.).max(0.)
        } else {
            0.
        };
        let layer = || {
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(self.f(size.x))
                .h(self.f(size.y))
                .rounded(self.f(radius))
        };
        let mut out = div().absolute().left_0().top_0().size_full();
        if flag("shadowEnabled") {
            let color = eval.color(id, "shadowColor").unwrap_or(Rgba::rgb(0x000000));
            let opacity = num("shadowOpacity", 1.).clamp(0., 1.) as f32;
            out = out.child(layer().shadow(vec![gpui::BoxShadow {
                color: hsla(color).opacity(opacity),
                offset: gpui::point(
                    self.f(num("shadowHorizontalOffset", 0.)),
                    self.f(num("shadowVerticalOffset", 0.)),
                ),
                // GPUI's shadow blur is a Gaussian's sigma; Qt's shadow, like its blur,
                // is about a 4.5th of the radius, measured against Qt.
                blur_radius: self.f(num("shadowBlur", 1.).clamp(0., 1.)
                    * num("blurMax", 32.).max(0.)
                    * (1. + num("blurMultiplier", 0.).max(0.))
                    / 4.5),
                // shadowScale grows the shadow around the item's center.
                spread_radius:
                    self.f((num("shadowScale", 1.).max(0.) - 1.) * size.x.min(size.y) / 2.),
                inset: false,
            }]));
        }
        out = out.child(
            div()
                .absolute()
                .left(self.f(-source_geometry.origin.x))
                .top(self.f(-source_geometry.origin.y))
                .size_full()
                .child(element),
        );
        Some(out.into_any_element())
    }

    /// What an instance of a project component looks like: the component file drawn at
    /// the instance's size, with the values the instance sets. Its items are not
    /// selectable: only the instance's box is recorded.
    /// What a Loader loads: its `sourceComponent: Type { ... }`, or the file its `source`
    /// names, beside the open file.
    fn loaded_document(&self, id: ItemId) -> Option<scene::SceneDocument> {
        let eval = self.eval;
        let doc = eval.document();
        if eval.is_declared(id, "active") && !eval.value(id, "active").truthy() {
            return None;
        }
        if let Some(inline) = doc.delegate_document(id) {
            return Some(inline);
        }
        let source = eval.text(id, "source").filter(|s| !s.is_empty())?;
        let source = source
            .trim_start_matches("qrc:/")
            .trim_start_matches("file://");
        let path = self.base_dir.as_deref()?.join(source);
        let text = std::fs::read_to_string(&path).ok()?;
        let types = scene::components::file_types(&path, &scene::TypeRegistry::builtin());
        scene::SceneDocument::from_qml_with_types(&text, std::sync::Arc::new(types))
            .ok()
            .map(|loaded| loaded.document)
    }

    fn component_instance(&self, id: ItemId, size: Vec2) -> Option<AnyElement> {
        use std::cell::Cell;
        thread_local! {
            static DEPTH: Cell<usize> = const { Cell::new(0) };
        }
        let eval = self.eval;
        let doc = eval.document();
        let item = doc.item(id)?;
        let info = doc.types().get(&item.type_name)?;
        let loader = item.type_name == "Loader";
        if !loader && !scene::components::is_component(info) {
            return None;
        }
        // A component that holds itself, directly or not, stops somewhere.
        if DEPTH.with(Cell::get) >= 8 {
            return None;
        }
        let mut file = if loader {
            self.loaded_document(id)?
        } else {
            match doc.inline_component(info.name) {
                Some(inline) => inline,
                None => component_document(self.base_dir.as_deref()?, info.name)?,
            }
        };
        // The component sees the same singletons and data as the file it is used in.
        file.set_globals(doc.globals().clone());
        let root = file.root();
        let mut passed = vec![
            ("x", scene::PropValue::Number(0.)),
            ("y", scene::PropValue::Number(0.)),
            ("width", scene::PropValue::Number(size.x)),
            ("height", scene::PropValue::Number(size.y)),
        ];
        for spec in info.props.iter().filter(|_| !loader) {
            if matches!(spec.name, "x" | "y" | "z" | "width" | "height")
                || !eval.is_declared(id, spec.name)
            {
                continue;
            }
            if let Some(value) = scene::eval::to_prop_value(spec.kind, eval.value(id, spec.name)) {
                passed.push((spec.name, value));
            }
        }
        // A value for a `property alias` goes to the property it stands for.
        let passed: Vec<(ItemId, String, scene::PropValue)> = passed
            .into_iter()
            .map(
                |(name, value)| match scene::components::alias_target(&file, name) {
                    Some((target, prop)) => (target, prop, value),
                    None => (root, name.to_string(), value),
                },
            )
            .collect();
        let evaluator = |state| {
            passed.iter().fold(
                Evaluator::with_measure(&file, state, eval.measure()),
                |inner, (target, name, value)| inner.with_override(*target, name, value.clone()),
            )
        };
        // The component runs: the first of its states whose `when` holds is the one shown.
        let active = scene::components::running_state(&evaluator(None));
        let inner = evaluator(active);
        let mut renderer = SceneRenderer {
            eval: &inner,
            base_dir: self.base_dir.clone(),
            boxes: Vec::new(),
            scale: self.scale,
            hidden: HashSet::new(),
            bare: HashSet::new(),
            force_visible: Some(root),
        };
        DEPTH.with(|d| d.set(d.get() + 1));
        let element = renderer.render_root();
        DEPTH.with(|d| d.set(d.get() - 1));
        element
    }

    /// A window's or page's `menuBar` and `header` along its top and `footer` along its
    /// bottom, across its width. Like delegates, they are not selectable.
    fn bars(&self, id: ItemId, size: Vec2) -> Vec<AnyElement> {
        let eval = self.eval;
        let is_window = eval
            .document()
            .item(id)
            .is_some_and(|item| matches!(item.type_name.as_str(), "ApplicationWindow" | "Page"));
        if !is_window {
            return Vec::new();
        }
        let [menu, header, footer] = eval.bars(id);
        [
            ("menuBar", 0., menu),
            ("header", menu, header),
            ("footer", size.y - footer, footer),
        ]
        .into_iter()
        .filter(|(_, _, height)| *height > 0.)
        .filter_map(|(name, top, height)| self.part(id, name, 0., top, size.x, height))
        .collect()
    }

    /// A control's `background: ...` across its whole box and its `contentItem: ...`
    /// inside its paddings, when the file sets them to objects, and a StackView's
    /// `initialItem: ...` across it.
    fn control_parts(&self, id: ItemId, size: Vec2) -> (Option<AnyElement>, Option<AnyElement>) {
        let doc = self.eval.document();
        let background = doc
            .slot(id, "background")
            .and_then(|_| self.part(id, "background", 0., 0., size.x, size.y));
        // A StackView shows its first page across itself.
        if doc.slot(id, "initialItem").is_some() {
            return (
                background,
                self.part(id, "initialItem", 0., 0., size.x, size.y),
            );
        }
        if doc.slot(id, "contentItem").is_none() {
            let label = background.as_ref().and_then(|_| {
                crate::controls_paint::is_control(&doc.item(id)?.type_name)
                    .then(|| crate::controls_paint::label_only(self.eval, id, size, self.scale))
                    .flatten()
            });
            return (background, label);
        }
        let content = doc.slot(id, "contentItem").and_then(|_| {
            let pad = |side: &str| self.eval.number(id, &format!("{side}Padding")).unwrap_or(0.);
            let (l, t, r, b) = (pad("left"), pad("top"), pad("right"), pad("bottom"));
            self.part(
                id,
                "contentItem",
                l,
                t,
                (size.x - l - r).max(0.),
                (size.y - t - b).max(0.),
            )
        });
        (background, content)
    }

    /// One of `id`'s parts (see [`scene::Evaluator::bar_document`]) drawn at `x`, `y` in
    /// a `w` x `h` box. Parts are not selectable.
    fn part(&self, id: ItemId, name: &str, x: f64, y: f64, w: f64, h: f64) -> Option<AnyElement> {
        let eval = self.eval;
        let bar = eval.bar_document(id, name)?;
        let root = bar.root();
        let inner = Evaluator::with_measure(&bar, None, eval.measure())
            .with_override(root, "x", scene::PropValue::Number(0.))
            .with_override(root, "y", scene::PropValue::Number(0.))
            .with_override(root, "width", scene::PropValue::Number(w))
            .with_override(root, "height", scene::PropValue::Number(h));
        let mut renderer = SceneRenderer {
            eval: &inner,
            base_dir: self.base_dir.clone(),
            boxes: Vec::new(),
            scale: self.scale,
            hidden: HashSet::new(),
            bare: HashSet::new(),
            force_visible: Some(root),
        };
        let element = renderer.render_root()?;
        Some(
            div()
                .absolute()
                .left(self.f(x))
                .top(self.f(y))
                .w(self.f(w))
                .h(self.f(h))
                .child(element)
                .into_any_element(),
        )
    }

    /// A view's delegate drawn once per model row, laid out the way the view arranges
    /// them. Delegates are not selectable: their boxes are left out.
    fn delegates(&self, id: ItemId, size: Vec2) -> Vec<AnyElement> {
        let eval = self.eval;
        let doc = eval.document();
        let Some(item) = doc.item(id) else {
            return Vec::new();
        };
        if !scene::list_model::is_view(&item.type_name) {
            return Vec::new();
        }
        let Some(source) = doc.delegate(id) else {
            return Vec::new();
        };
        let Some(base) = delegate_document(doc, id, source) else {
            return Vec::new();
        };
        let rows = eval.model_rows(id);
        let kind = item.type_name.as_str();
        let horizontal = eval.enum_name(id, "orientation").as_deref() == Some("Horizontal");
        let spacing = eval.number(id, "spacing").unwrap_or(0.);
        let (cell_w, cell_h) = (
            eval.number(id, "cellWidth").unwrap_or(100.).max(1.),
            eval.number(id, "cellHeight").unwrap_or(100.).max(1.),
        );
        let columns = ((size.x / cell_w).floor() as usize).max(1);
        let mut rows = rows;
        // A PathView shows pathItemCount delegates at most, spread along its path.
        if kind == "PathView" {
            if let Some(limit) = eval.number(id, "pathItemCount").filter(|n| *n > 0.) {
                rows.truncate(limit as usize);
            }
        }
        let count = rows.len();
        let path_points = doc.view_path(id).map(|path| path.item_positions(count));
        let cells = if kind == "Repeater" {
            eval.repeater_cells(id)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        let mut cursor = 0.;
        // A list or grid scrolled to `contentX` and `contentY` (in Play mode) shows its
        // delegates moved up and left, and only those in view, as Qt creates them.
        let scroll = if matches!(kind, "ListView" | "GridView") {
            Vec2 {
                x: eval.number(id, "contentX").unwrap_or(0.),
                y: eval.number(id, "contentY").unwrap_or(0.),
            }
        } else {
            Vec2::default()
        };
        let (along, scrolled) = if horizontal {
            (size.x, scroll.x)
        } else {
            (size.y, scroll.y)
        };
        let mut extent = 0.;
        for (index, row) in rows.into_iter().enumerate() {
            let mut delegate = base.clone();
            let mut globals = (**delegate.globals()).clone();
            globals.extend(row);
            delegate.set_globals(std::sync::Arc::new(globals));
            let root = delegate.root();
            let mut delegate_eval = Evaluator::with_measure(&delegate, None, eval.measure());
            // A list's delegates fill its width (or height) unless they set their own.
            if kind == "ListView" {
                let (prop, full) = if horizontal {
                    ("height", size.y)
                } else {
                    ("width", size.x)
                };
                if delegate_eval.number(root, prop).unwrap_or(0.) <= 0. {
                    delegate_eval = Evaluator::with_measure(&delegate, None, eval.measure())
                        .with_override(root, prop, scene::PropValue::Number(full));
                }
            }
            let item_size = delegate_eval.geometry(root).size;
            let offset = match kind {
                "ListView" => {
                    let at = cursor;
                    let length = if horizontal { item_size.x } else { item_size.y };
                    cursor += length + spacing;
                    extent = at + length;
                    // Only what is in view is drawn; the rest is measured for scrolling.
                    if at + length - scrolled < 0. || at - scrolled > along {
                        continue;
                    }
                    if horizontal {
                        Vec2 {
                            x: at - scrolled,
                            y: 0.,
                        }
                    } else {
                        Vec2 {
                            x: 0.,
                            y: at - scrolled,
                        }
                    }
                }
                "GridView" => {
                    let y = (index / columns) as f64 * cell_h;
                    extent = y + cell_h;
                    if y + cell_h - scroll.y < 0. || y - scroll.y > size.y {
                        continue;
                    }
                    Vec2 {
                        x: (index % columns) as f64 * cell_w - scroll.x,
                        y: y - scroll.y,
                    }
                }
                "Repeater" => cells.get(index).map_or(Vec2::default(), |cell| cell.origin),
                // Centered on its point along the path.
                "PathView" if path_points.is_some() => {
                    let (x, y) = path_points.as_ref().expect("checked")[index];
                    Vec2 {
                        x: x - item_size.x / 2.,
                        y: y - item_size.y / 2.,
                    }
                }
                // Around an ellipse inside the view, a stand-in for a path kept as text.
                "PathView" => {
                    let angle = std::f64::consts::TAU * index as f64 / count.max(1) as f64
                        - std::f64::consts::FRAC_PI_2;
                    Vec2 {
                        x: size.x / 2. + (size.x - item_size.x) / 2. * angle.cos()
                            - item_size.x / 2.,
                        y: size.y / 2. + (size.y - item_size.y) / 2. * angle.sin()
                            - item_size.y / 2.,
                    }
                }
                _ => Vec2::default(),
            };
            let mut renderer = SceneRenderer {
                eval: &delegate_eval,
                base_dir: self.base_dir.clone(),
                boxes: Vec::new(),
                scale: self.scale,
                hidden: HashSet::new(),
                bare: HashSet::new(),
                force_visible: None,
            };
            if let Some(element) = renderer.render_root() {
                out.push(
                    div()
                        .absolute()
                        .left(self.f(offset.x))
                        .top(self.f(offset.y))
                        .child(element)
                        .into_any_element(),
                );
            }
        }
        if matches!(kind, "ListView" | "GridView") {
            VIEW_EXTENTS.with(|extents| extents.borrow_mut().insert(id, extent));
        }
        out
    }

    /// The item's own drawing, by type.
    fn decorate(&self, id: ItemId, base: Div, size: Vec2) -> Div {
        let eval = self.eval;
        let Some(item) = eval.document().item(id) else {
            return base;
        };
        match item.type_name.as_str() {
            "Rectangle" => {
                let radius = eval
                    .number(id, "radius")
                    .unwrap_or(0.)
                    .clamp(0., size.x.min(size.y) / 2.);
                let border = eval.border_width(id);
                let base = match eval.gradient(id) {
                    // GPUI gradients have two stops, so each pair of stops is a piece.
                    Some((horizontal, stops)) => {
                        let mut pieces = crate::gradient_editor::strip(&stops, horizontal);
                        let r = self.f(radius);
                        let count = pieces.len();
                        if let Some(first) = pieces.first_mut() {
                            let piece = std::mem::replace(first, div());
                            *first = if horizontal {
                                piece.rounded_tl(r).rounded_bl(r)
                            } else {
                                piece.rounded_tl(r).rounded_tr(r)
                            };
                        }
                        if let Some(last) = pieces.last_mut() {
                            let piece = std::mem::replace(last, div());
                            *last = match (horizontal, count == 1) {
                                (_, true) => piece.rounded(r),
                                (true, false) => piece.rounded_tr(r).rounded_br(r),
                                (false, false) => piece.rounded_bl(r).rounded_br(r),
                            };
                        }
                        base.children(pieces)
                    }
                    None => base.bg(hsla(eval.color(id, "color").unwrap_or(Rgba::rgb(0xffffff)))),
                };
                base.rounded(self.f(radius)).when(border > 0., |el| {
                    el.border(self.f(border)).border_color(hsla(
                        eval.color(id, "border.color")
                            .unwrap_or(Rgba::rgb(0x000000)),
                    ))
                })
            }
            // A window's content is drawn on its color.
            "Window" | "ApplicationWindow" => {
                base.bg(hsla(eval.color(id, "color").unwrap_or(Rgba::rgb(0xffffff))))
            }
            name if scene::studio_shapes::is_shape(name) => {
                match crate::shape_paint::shape_paint(eval, id, size) {
                    Some(paint) => {
                        base.child(crate::shape_paint::shape_element(paint, size, self.scale))
                    }
                    None => base,
                }
            }
            "Text" | "Label" | "TextEdit" | "TextInput" => self.text(id, base),
            "Image" | "AnimatedImage" | "BorderImage" => self.image(id, base, size),
            // A control with its own background or content item draws those instead of
            // its style's look, keeping its label when only the background is its own.
            name if crate::controls_paint::is_control(name)
                && (eval.document().slot(id, "background").is_some()
                    || eval.document().slot(id, "contentItem").is_some()) =>
            {
                // See `control_parts`.
                base
            }
            name if crate::controls_paint::is_control(name) => {
                match crate::controls_paint::control(eval, id, size, self.scale) {
                    Some(children) => base.children(children),
                    None => base,
                }
            }
            // Item and the positioners and layouts draw nothing themselves.
            _ => base,
        }
    }

    fn text(&self, id: ItemId, base: Div) -> Div {
        let eval = self.eval;
        let font = eval.font(id);
        let display = eval.display_text(id);
        let h_align = eval
            .enum_name(id, "horizontalAlignment")
            .unwrap_or_default();
        let v_align = eval.enum_name(id, "verticalAlignment").unwrap_or_default();
        let elide = eval.enum_name(id, "elide").unwrap_or_default();
        let wraps = eval.wraps(id);
        let underline = eval.value(id, "font.underline").truthy();
        let strikeout = eval.value(id, "font.strikeout").truthy();
        let weight = eval.font_weight(id);
        let color = hsla(eval.color(id, "color").unwrap_or(Rgba::rgb(0x000000)));
        let highlights: Vec<_> = display
            .spans
            .iter()
            .map(|span| (span.range.clone(), self.highlight(&span.style)))
            .collect();
        let content = StyledText::new(display.text).with_highlights(highlights);
        let line = div()
            .w_full()
            .text_align(match h_align.as_str() {
                "AlignHCenter" => TextAlign::Center,
                "AlignRight" => TextAlign::Right,
                _ => TextAlign::Left,
            })
            .when(!wraps, |el| el.whitespace_nowrap())
            .when(elide != "ElideNone" && !elide.is_empty(), |el| {
                let el = el.overflow_hidden().whitespace_nowrap();
                match elide.as_str() {
                    "ElideLeft" => el.text_ellipsis_start(),
                    "ElideMiddle" => el.text_ellipsis_middle(),
                    _ => el.text_ellipsis(),
                }
            })
            .child(content);
        base.flex()
            .flex_col()
            .map(|el| match v_align.as_str() {
                "AlignVCenter" => el.justify_center(),
                "AlignBottom" => el.justify_end(),
                _ => el.justify_start(),
            })
            .text_size(self.f(font.pixel_size))
            .line_height(self.f(font.line_height()))
            .when_some(font.family.clone(), |el, family| el.font_family(family))
            .font_weight(FontWeight(f32::from(weight)))
            .when(font.bold && weight < 600, |el| {
                el.font_weight(FontWeight::BOLD)
            })
            .when(font.italic, |el| el.italic())
            .when(underline, |el| el.underline().text_decoration_color(color))
            .when(strikeout, |el| {
                el.line_through().text_decoration_color(color)
            })
            .text_color(color)
            .child(line)
    }

    /// How a styled range of rich text is drawn.
    fn highlight(&self, style: &scene::rich_text::SpanStyle) -> HighlightStyle {
        let thickness = px(self.scale.max(1.) as f32);
        let color = style.color.map(hsla);
        HighlightStyle {
            color,
            font_weight: style.bold.map(|bold| {
                if bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                }
            }),
            font_style: style.italic.map(|italic| {
                if italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                }
            }),
            underline: (style.underline == Some(true)).then_some(UnderlineStyle {
                thickness,
                color,
                wavy: false,
            }),
            strikethrough: (style.strike == Some(true))
                .then_some(StrikethroughStyle { thickness, color }),
            ..HighlightStyle::default()
        }
    }

    /// Where an Image's `source` is on disk, if it can be found.
    fn image_path(&self, source: &str) -> Option<PathBuf> {
        find_image(self.base_dir.as_deref(), source)
    }

    fn image(&self, id: ItemId, base: Div, size: Vec2) -> Div {
        let eval = self.eval;
        let source = eval.text(id, "source").unwrap_or_default();
        let fit = match eval.enum_name(id, "fillMode").as_deref() {
            Some("PreserveAspectFit") => ObjectFit::Contain,
            Some("PreserveAspectCrop") => ObjectFit::Cover,
            Some("Pad") => ObjectFit::None,
            _ => ObjectFit::Fill,
        };
        let name: SharedString = Path::new(&source)
            .file_name()
            .map_or("Image".into(), |n| n.to_string_lossy().into_owned())
            .into();
        let label_size = self.f(10.);
        let placeholder = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .bg(rgb(0xd8d8d8))
                .border_1()
                .border_color(rgb(0xb0b0b0))
                .text_size(label_size)
                .text_color(rgb(0x606060))
                .whitespace_nowrap()
                // Too small to read the file name: just the grey box.
                .when(size.x >= 48. && size.y >= 16., |el| el.child(name.clone()))
        };
        let Some(path) = self.image_path(&source) else {
            return base.child(placeholder());
        };
        if !crate::image_paint::is_raster(&path) {
            // Vector images go through GPUI's own image element.
            let fallback = placeholder.clone();
            return base.child(
                img(path)
                    .size_full()
                    .object_fit(fit)
                    .with_fallback(move || fallback().into_any_element()),
            );
        }
        let Some((picture, draws, mirror, frame)) = self.image_layout(id, size) else {
            return base.child(placeholder());
        };
        base.child(crate::image_paint::element(
            picture, draws, frame, mirror, self.scale,
        ))
    }

    /// A raster image item's picture, where its pieces go, whether it is mirrored and
    /// which frame it shows.
    #[allow(clippy::type_complexity)]
    fn image_layout(
        &self,
        id: ItemId,
        size: Vec2,
    ) -> Option<(
        std::sync::Arc<crate::image_paint::Picture>,
        Vec<crate::image_paint::Draw>,
        bool,
        crate::image_paint::Frame,
    )> {
        let eval = self.eval;
        let source = eval.text(id, "source").unwrap_or_default();
        let path = self.image_path(&source)?;
        if !crate::image_paint::is_raster(&path) {
            return None;
        }
        let picture = crate::image_paint::picture(&path)?;
        let type_name = eval
            .document()
            .item(id)
            .map(|item| item.type_name.clone())
            .unwrap_or_default();
        let playing = type_name == "AnimatedImage"
            && eval.value(id, "playing").truthy()
            && !eval.value(id, "paused").truthy();
        let enum_of = |prop: &str| eval.enum_name(id, prop).unwrap_or_default();
        let num = |prop: &str| eval.number(id, prop).unwrap_or(0.);
        let item_size = (size.x, size.y);
        let draws = if type_name == "BorderImage" {
            crate::image_paint::border_draws(
                item_size,
                picture.size,
                crate::image_paint::Borders {
                    left: num("border.left"),
                    right: num("border.right"),
                    top: num("border.top"),
                    bottom: num("border.bottom"),
                },
                &enum_of("horizontalTileMode"),
                &enum_of("verticalTileMode"),
            )
        } else {
            let declared = eval
                .document()
                .item(id)
                .and_then(|item| item.props.get("sourceSize").cloned());
            let source_size = match declared {
                Some(scene::PropValue::Size(v)) => Some((v.x, v.y)),
                _ => Some((num("sourceSize.width"), num("sourceSize.height"))),
            };
            crate::image_paint::image_draws(
                item_size,
                crate::image_paint::natural_size(picture.size, source_size),
                &enum_of("fillMode"),
                &enum_of("horizontalAlignment"),
                &enum_of("verticalAlignment"),
            )
        };
        let frame = if playing && picture.delays.len() > 1 {
            crate::image_paint::Frame::Playing {
                speed: eval.number(id, "speed").unwrap_or(1.),
            }
        } else if type_name == "AnimatedImage" {
            crate::image_paint::Frame::Fixed(num("currentFrame").max(0.) as usize)
        } else {
            crate::image_paint::Frame::Fixed(0)
        };
        let mirror = eval.value(id, "mirror").truthy();
        Some((picture, draws, mirror, frame))
    }

    /// For the rotated painter: an image's picture and pieces, at a fixed frame.
    #[allow(clippy::type_complexity)]
    pub fn image_draws(
        &self,
        id: ItemId,
        size: Vec2,
    ) -> Option<(
        std::sync::Arc<crate::image_paint::Picture>,
        Vec<crate::image_paint::Draw>,
        bool,
        usize,
    )> {
        let (picture, draws, mirror, frame) = self.image_layout(id, size)?;
        let frame = match frame {
            crate::image_paint::Frame::Fixed(frame) => frame,
            crate::image_paint::Frame::Playing { .. } => 0,
        };
        Some((picture, draws, mirror, frame))
    }
}

/// Component `name` from `dir`, read again when its file changes.
fn component_document(dir: &Path, name: &str) -> Option<scene::SceneDocument> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    type Cached = (Option<std::time::SystemTime>, Option<scene::SceneDocument>);
    thread_local! {
        static CACHE: RefCell<HashMap<PathBuf, Cached>> = RefCell::new(HashMap::new());
    }
    let path = scene::components::locate(dir, name)?;
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if let Some(found) = CACHE.with(|cache| {
        cache
            .borrow()
            .get(&path)
            .filter(|(at, _)| *at == modified)
            .map(|(_, doc)| doc.clone())
    }) {
        return found;
    }
    let read = std::fs::read_to_string(&path).ok().and_then(|text| {
        let types = scene::components::file_types(&path, &scene::TypeRegistry::builtin());
        scene::SceneDocument::from_qml_with_types(&text, std::sync::Arc::new(types))
            .ok()
            .map(|loaded| loaded.document)
    });
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(path, (modified, read.clone()));
    });
    read
}

/// A view's delegate as a document, read once per delegate text and file header.
fn delegate_document(
    doc: &scene::SceneDocument,
    id: ItemId,
    source: &str,
) -> Option<scene::SceneDocument> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static CACHE: RefCell<HashMap<String, Option<scene::SceneDocument>>> =
            RefCell::new(HashMap::new());
    }
    let key = source.to_string();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        let mut delegate = cache
            .entry(key)
            .or_insert_with(|| doc.delegate_document(id))
            .clone()?;
        delegate.set_globals(doc.globals().clone());
        Some(delegate)
    })
}

/// Where an image `source` is on disk, relative to `base_dir` (the open file's folder)
/// unless it is a `file:` URL. Web addresses are not looked up.
pub fn find_image(base_dir: Option<&Path>, source: &str) -> Option<PathBuf> {
    if source.is_empty() || source.starts_with("http:") || source.starts_with("https:") {
        return None;
    }
    let path = source
        .strip_prefix("file://")
        .or_else(|| source.strip_prefix("qrc:/"))
        .or_else(|| source.strip_prefix("qrc:"))
        .unwrap_or(source);
    let path = Path::new(path);
    let path = if path.is_absolute() && source.starts_with("file:") {
        path.to_path_buf()
    } else {
        let relative = path.strip_prefix("/").unwrap_or(path);
        base_dir?.join(relative)
    };
    if path.is_file() {
        return Some(path);
    }
    // As Qt does, a source without a suffix finds the file with an image format's suffix.
    if path.extension().is_none() {
        for suffix in ["png", "jpg", "jpeg", "svg", "webp", "gif", "bmp", "svgz"] {
            let found = path.with_extension(suffix);
            if found.is_file() {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod image_tests {
    use super::find_image;

    #[test]
    fn sources_without_a_suffix_find_the_image() {
        let dir = std::env::temp_dir().join(format!("find-image-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("images")).unwrap();
        std::fs::write(dir.join("images/logo.png"), b"png").unwrap();
        assert_eq!(
            find_image(Some(&dir), "images/logo"),
            Some(dir.join("images/logo.png"))
        );
        assert_eq!(find_image(Some(&dir), "images/logo.jpg"), None);
        assert_eq!(find_image(Some(&dir), "images/none"), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
