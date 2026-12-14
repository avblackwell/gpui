//! Draws a scene as GPUI elements, the way QtQuick would show it.
//!
//! Every item becomes an absolutely positioned `div` inside its parent's, so opacity,
//! visibility and clipping apply to whole subtrees as in Qt. Values come from a
//! [`scene::Evaluator`], so bindings, anchors and layouts are applied.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui::{
    div, img, prelude::*, px, rgb, AnyElement, Div, FontStyle, FontWeight, HighlightStyle, Hsla,
    ObjectFit, Pixels, SharedString, StrikethroughStyle, StyledText, TextAlign, TextRun,
    UnderlineStyle, WindowTextSystem,
};
use runtime::{InstanceKind, InstanceRequest, InstanceView};
use scene::eval::{Font, TextMeasure};
use scene::{Evaluator, ItemId, PropValue, Rect, Rgba, Vec2};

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
        // From the file's header on disk, else from the whole file in memory.
        let size = imagesize::size(&path)
            .ok()
            .or_else(|| imagesize::blob_size(&scene::files::read(&path).ok()?).ok())?;
        Some(Vec2 {
            x: size.width as f64,
            y: size.height as f64,
        })
    }

    fn call_script(
        &self,
        file: &str,
        function: &str,
        args: &[scene::Value],
    ) -> Option<scene::Value> {
        let file = file
            .trim_start_matches("qrc:/")
            .trim_start_matches("file://");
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
    /// An item drawn even though it is not visible, such as a preview's own root.
    pub force_visible: Option<ItemId>,
    /// Play mode: the parts of the design made while it runs (delegates' rows, what
    /// Loaders load, StackView pages, components' insides, objects code made), by key.
    /// With them, those parts are drawn as they run and their items' boxes are
    /// recorded; without, they are drawn as the file has them and take no clicks.
    pub instances: Option<&'a HashMap<String, InstanceView>>,
    /// Parts to make, or to give new roles, before the next frame
    /// ([`runtime::Runtime::ensure`]).
    pub requests: Vec<InstanceRequest>,
    /// The instance being drawn, whose items have other ids in the running design.
    pub current: Option<&'a InstanceView>,
}

impl<'a> SceneRenderer<'a> {
    fn f(&self, n: f64) -> Pixels {
        px((n * self.scale) as f32)
    }

    /// The id item `id` of the document being drawn has in the running design.
    fn global(&self, id: ItemId) -> ItemId {
        self.current
            .and_then(|view| view.map.get(&id).copied())
            .unwrap_or(id)
    }

    /// The running instance `key`, in Play mode. Asks for it to be made, or given new
    /// roles or base values, when it is missing or has other ones.
    #[allow(clippy::too_many_arguments)]
    fn instance(
        &mut self,
        key: String,
        doc: &scene::SceneDocument,
        roles: &HashMap<String, PropValue>,
        base: &[(ItemId, String, PropValue)],
        owner: ItemId,
        kind: InstanceKind,
        props: Option<String>,
    ) -> Option<&'a InstanceView> {
        let instances = self.instances?;
        let found = instances.get(&key);
        if found.is_none_or(|view| view.roles != *roles || view.base != base) {
            self.requests.push(InstanceRequest {
                key,
                doc: doc.clone(),
                roles: roles.clone(),
                base: base.to_vec(),
                owner: self.global(owner),
                kind,
                props,
            });
        }
        found
    }

    /// Draws a part of the design that is a document of its own, evaluated by `eval`
    /// (see [`Self::part_eval`]). When it runs as `view`, its items' boxes are recorded,
    /// with its top left corner at `origin` in the scene and under `clip`.
    fn draw_part(
        &mut self,
        eval: &Evaluator<'_>,
        view: Option<&'a InstanceView>,
        force_root: bool,
        origin: Vec2,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> Option<AnyElement> {
        let root = eval.document().root();
        let mut renderer = SceneRenderer {
            eval,
            base_dir: self.base_dir.clone(),
            boxes: Vec::new(),
            scale: self.scale,
            hidden: HashSet::new(),
            bare: HashSet::new(),
            force_visible: force_root.then_some(root),
            instances: self.instances,
            requests: Vec::new(),
            current: view,
        };
        let element = renderer.render_root();
        self.requests.append(&mut renderer.requests);
        if view.is_some() {
            for mut b in renderer.boxes {
                b.rect.origin.x += origin.x;
                b.rect.origin.y += origin.y;
                if let Some(quad) = &mut b.quad {
                    for p in quad.iter_mut() {
                        p.0 += origin.x;
                        p.1 += origin.y;
                    }
                }
                let moved = b
                    .clip
                    .map(|(l, t, r, bt)| (l + origin.x, t + origin.y, r + origin.x, bt + origin.y));
                b.clip = match (moved, clip) {
                    (Some((l, t, r, bt)), Some((cl, ct, cr, cb))) => {
                        Some((l.max(cl), t.max(ct), r.min(cr), bt.min(cb)))
                    }
                    (one, other) => one.or(other),
                };
                self.boxes.push(b);
            }
        }
        element
    }

    /// An evaluator for a part's document `doc`: as it runs, or with `base` laid over
    /// what the file says.
    fn part_eval<'d>(
        &self,
        doc: &'d scene::SceneDocument,
        view: Option<&InstanceView>,
        base: &[(ItemId, String, PropValue)],
    ) -> Evaluator<'d>
    where
        'a: 'd,
    {
        let eval = Evaluator::with_measure(doc, None, self.eval.measure());
        match view {
            Some(view) => view.apply(eval),
            None => base.iter().fold(eval, |eval, (id, prop, value)| {
                eval.with_override(*id, prop, value.clone())
            }),
        }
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
            id: self.global(id),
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
        let rotation = eval.number(id, "rotation").unwrap_or(0.);
        let turned = rotation
            .rem_euclid(360.)
            .min(360. - rotation.rem_euclid(360.))
            > 0.01;
        if turned {
            return Some(self.render_rotated(id, geometry, scene_rect, rotation, child_clip));
        }
        let base = div()
            .absolute()
            .left(self.f(geometry.origin.x))
            .top(self.f(geometry.origin.y))
            .w(self.f(geometry.size.x))
            .h(self.f(geometry.size.y))
            .when(opacity < 1., |el| el.opacity(opacity))
            .when_some(scene_font_family(), |el, family| el.font_family(family))
            .when(child_clip != clip, |el| el.overflow_hidden());
        let el = if self.bare.contains(&id) {
            base
        } else {
            self.decorate(id, base, geometry.size)
        };
        // A scrolled Flickable shows its content moved by contentX and contentY.
        let offset = eval.content_offset(id);
        let content_origin = Vec2 {
            x: scene_rect.origin.x + offset.x,
            y: scene_rect.origin.y + offset.y,
        };
        // A project component's instance shows the component, under its own children.
        let mut children: Vec<AnyElement> = self
            .component_instance(id, geometry.size, content_origin, child_clip)
            .into_iter()
            .collect();
        children.extend(
            eval.paint_order(id)
                .into_iter()
                .filter_map(|child| self.render_item(child, content_origin, child_clip)),
        );
        children.extend(self.delegates(id, geometry.size, content_origin, child_clip));
        children.extend(self.created(id, content_origin, child_clip));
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
        Some(el.into_any_element())
    }

    fn render_rotated(
        &mut self,
        id: ItemId,
        geometry: Rect,
        scene_rect: Rect,
        rotation: f64,
        child_clip: Option<(f64, f64, f64, f64)>,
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
        let paint = rp::element(cmds, self.scale).into_any_element();
        div()
            .absolute()
            .left(self.f(geometry.origin.x))
            .top(self.f(geometry.origin.y))
            .w(self.f(geometry.size.x))
            .h(self.f(geometry.size.y))
            .child(paint)
            .into_any_element()
    }

    /// What a Loader loads: its `sourceComponent` (`Type { ... }` or a `Component`'s id),
    /// or the file its `source` names, beside the open file. With a name for it that
    /// changes when the Loader loads something else.
    fn loaded_document(&self, id: ItemId) -> Option<(String, scene::SceneDocument)> {
        let eval = self.eval;
        let doc = eval.document();
        if eval.is_declared(id, "active") && !eval.value(id, "active").truthy() {
            return None;
        }
        // Code set `sourceComponent` to a component, or a binding names one.
        if let Some(desc) = eval
            .text(id, "sourceComponent")
            .and_then(|text| text.strip_prefix("qmlcomponent:").map(str::to_string))
        {
            let parsed: serde_json::Value = serde_json::from_str(&desc).ok()?;
            return runtime::component_document(doc, self.base_dir.as_deref(), &parsed)
                .map(|loaded| (desc, loaded));
        }
        if let Some(inline) = doc.delegate_document(id) {
            return Some(("inline".into(), inline));
        }
        if let Some(scene::PropValue::Binding(expr)) = doc
            .item(id)
            .and_then(|item| item.props.get("sourceComponent"))
        {
            let name = expr.source.trim();
            if let Some(found) = doc.component_document(name) {
                return Some((name.to_string(), found));
            }
        }
        let source = eval.text(id, "source").filter(|s| !s.is_empty())?;
        let desc = serde_json::json!({ "url": source });
        let mut loaded = runtime::component_document(doc, self.base_dir.as_deref(), &desc)?;
        loaded.set_globals(doc.globals().clone());
        Some((source, loaded))
    }

    /// The page on top of a StackView, as the running design describes it in `__page`:
    /// a file, a `Component`'s id or the view's inline `initialItem`. Its name, the
    /// document and the values to give its root.
    fn stack_page(&self, id: ItemId) -> Option<(String, scene::SceneDocument, Option<String>)> {
        let eval = self.eval;
        let doc = eval.document();
        let text = eval.text(id, "__page").filter(|t| !t.is_empty())?;
        let page: serde_json::Value = serde_json::from_str(&text).ok()?;
        let serial = page
            .get("n")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let found = if page.get("slot").is_some() {
            doc.slot_document(id, "initialItem")
        } else {
            runtime::component_document(doc, self.base_dir.as_deref(), &page)
        }?;
        let props = page.get("props").map(|p| p.to_string());
        Some((serial.to_string(), found, props))
    }

    /// What an instance of a project component looks like: the component file drawn at
    /// the instance's size, with the values the instance sets; and likewise what a
    /// Loader loads and a StackView's top page. In Play mode each runs, and its items
    /// take clicks.
    fn component_instance(
        &mut self,
        id: ItemId,
        size: Vec2,
        origin: Vec2,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> Option<AnyElement> {
        use std::cell::Cell;
        thread_local! {
            static DEPTH: Cell<usize> = const { Cell::new(0) };
        }
        let eval = self.eval;
        let doc = eval.document();
        let item = doc.item(id)?;
        let info = doc.types().get(&item.type_name)?;
        let loader = item.type_name == "Loader";
        let stack = item.type_name.rsplit('.').next() == Some("StackView");
        if !loader && !stack && !scene::components::is_component(info) {
            return None;
        }
        // A component that holds itself, directly or not, stops somewhere.
        if DEPTH.with(Cell::get) >= 8 {
            return None;
        }
        let gid = self.global(id).as_uuid();
        let (key, mut file, kind, props) = if stack {
            let (serial, page, props) = self.stack_page(id)?;
            (
                format!("page:{gid}:{serial}"),
                page,
                InstanceKind::Page,
                props,
            )
        } else if loader {
            let (name, loaded) = self.loaded_document(id)?;
            (
                format!("loader:{gid}:{name}"),
                loaded,
                InstanceKind::Loaded,
                None,
            )
        } else {
            let file = match doc.inline_component(info.name) {
                Some(inline) => inline,
                None => component_document(self.base_dir.as_deref()?, info.name)?,
            };
            (
                format!("component:{gid}"),
                file,
                InstanceKind::Component,
                None,
            )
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
        for spec in info
            .props
            .iter()
            .filter(|_| kind == InstanceKind::Component)
        {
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
        let view = self.instance(key, &file, &HashMap::new(), &passed, id, kind, props);
        let evaluator = |state| {
            let inner = Evaluator::with_measure(&file, state, eval.measure());
            match view {
                Some(view) => view.apply(inner),
                None => passed.iter().fold(inner, |inner, (target, name, value)| {
                    inner.with_override(*target, name, value.clone())
                }),
            }
        };
        // The component runs: the first of its states whose `when` holds is the one shown.
        let active = scene::components::running_state(&evaluator(None));
        let inner = evaluator(active);
        DEPTH.with(|d| d.set(d.get() + 1));
        let element = self.draw_part(&inner, view, true, origin, clip);
        DEPTH.with(|d| d.set(d.get() - 1));
        element
    }

    /// The objects code made in item `id`, in Play mode, in the order they were made.
    fn created(
        &mut self,
        id: ItemId,
        origin: Vec2,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> Vec<AnyElement> {
        let Some(instances) = self.instances else {
            return Vec::new();
        };
        let owner = self.global(id);
        let mut made: Vec<(u64, &'a InstanceView)> = instances
            .iter()
            .filter(|(_, view)| view.kind == InstanceKind::Created && view.owner == owner)
            .filter_map(|(key, view)| Some((key.strip_prefix("created:")?.parse().ok()?, view)))
            .collect();
        made.sort_by_key(|(n, _)| *n);
        made.into_iter()
            .filter_map(|(_, view)| {
                let eval = self.part_eval(&view.doc, Some(view), &[]);
                // A document's root sits at its corner; an object made in an item sits
                // at its own `x` and `y` there.
                let root = view.doc.root();
                let at = |prop: &str| {
                    view.overrides
                        .iter()
                        .rev()
                        .find(|(id, p, _)| *id == root && p == prop)
                        .and_then(|(_, _, value)| match value {
                            PropValue::Number(n) => Some(*n),
                            PropValue::Int(n) => Some(*n as f64),
                            _ => None,
                        })
                        .or_else(|| eval.number(root, prop))
                        .unwrap_or(0.)
                };
                let (x, y) = (at("x"), at("y"));
                let here = Vec2 {
                    x: origin.x + x,
                    y: origin.y + y,
                };
                let element = self.draw_part(&eval, Some(view), false, here, clip)?;
                Some(
                    div()
                        .absolute()
                        .left(self.f(x))
                        .top(self.f(y))
                        .child(element)
                        .into_any_element(),
                )
            })
            .collect()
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
            let pad = |side: &str| {
                self.eval
                    .number(id, &format!("{side}Padding"))
                    .unwrap_or(0.)
            };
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
            instances: None,
            requests: Vec::new(),
            current: None,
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
    /// them. Delegates are not selectable in the editor: their boxes are left out. In
    /// Play mode each row runs, and its items take clicks.
    fn delegates(
        &mut self,
        id: ItemId,
        size: Vec2,
        origin: Vec2,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> Vec<AnyElement> {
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
        let current = eval.number(id, "currentIndex");
        let gid = self.global(id);
        for (index, row) in rows.into_iter().enumerate() {
            let mut delegate = base.clone();
            let mut globals = (**delegate.globals()).clone();
            let mut roles = row;
            // The view's attached properties: `ListView.isCurrentItem`.
            if matches!(kind, "ListView" | "GridView" | "PathView") {
                roles.insert(
                    format!("{kind}.isCurrentItem"),
                    scene::PropValue::Bool(current == Some(index as f64)),
                );
            }
            globals.extend(roles.clone());
            delegate.set_globals(std::sync::Arc::new(globals));
            let root = delegate.root();
            let mut delegate_base = Vec::new();
            // A list's delegates fill its width (or height) unless they set their own.
            if kind == "ListView" {
                let (prop, full) = if horizontal {
                    ("height", size.y)
                } else {
                    ("width", size.x)
                };
                let own = Evaluator::with_measure(&delegate, None, eval.measure());
                if own.number(root, prop).unwrap_or(0.) <= 0. {
                    delegate_base.push((root, prop.to_string(), scene::PropValue::Number(full)));
                }
            }
            let view = self.instance(
                format!("delegate:{}:{index}", gid.as_uuid()),
                &delegate,
                &roles,
                &delegate_base,
                id,
                InstanceKind::Delegate { view: gid },
                None,
            );
            let delegate_eval = self.part_eval(&delegate, view, &delegate_base);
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
            let at = Vec2 {
                x: origin.x + offset.x,
                y: origin.y + offset.y,
            };
            if let Some(element) = self.draw_part(&delegate_eval, view, false, at, clip) {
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
            VIEW_EXTENTS.with(|extents| extents.borrow_mut().insert(gid, extent));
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
                        let mut pieces = crate::gradient::strip(&stops, horizontal);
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
    let modified = scene::files::modified(&path);
    if let Some(found) = CACHE.with(|cache| {
        cache
            .borrow()
            .get(&path)
            .filter(|(at, _)| *at == modified)
            .map(|(_, doc)| doc.clone())
    }) {
        return found;
    }
    let read = scene::files::read_to_string(&path).ok().and_then(|text| {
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
    if scene::files::is_file(&path) {
        return Some(path);
    }
    // As Qt does, a source without a suffix finds the file with an image format's suffix.
    if path.extension().is_none() {
        for suffix in ["png", "jpg", "jpeg", "svg", "webp", "gif", "bmp", "svgz"] {
            let found = path.with_extension(suffix);
            if scene::files::is_file(&found) {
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
