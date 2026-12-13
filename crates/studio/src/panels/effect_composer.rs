//! The Effect Composer view: build a 2D effect from a stack of nodes, see it on a sample,
//! save it as a component next to the open file and apply it to the selected item.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, Bounds, Context, Entity, IntoElement, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, Window,
};
use scene::{Evaluator, PropValue, Rgba, SceneDocument};

use super::{small_button, track_drag};
use crate::document::Document;
use crate::effect_composer::{self as model, Composition, NodeKind, ParamKind};
use crate::render::{GpuiMeasure, SceneRenderer};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// Colors a color value can be set to.
const SWATCHES: [u32; 8] = [
    0x000000, 0xffffff, 0x2d9cdb, 0x00d0ff, 0x41cd52, 0xf5c242, 0xeb5757, 0x9b51e0,
];
const PREVIEW: (f64, f64) = (240., 130.);

type SliderKey = (NodeKind, &'static str);

pub struct EffectComposerView {
    document: Entity<Document>,
    composition: Composition,
    /// The effect being edited, once it has a file.
    name: Entity<TextField>,
    /// Whether the composition differs from its saved file.
    dirty: bool,
    message: Option<(String, bool)>,
    sliders: Rc<RefCell<HashMap<SliderKey, Bounds<Pixels>>>>,
    dragging: Option<SliderKey>,
}

impl EffectComposerView {
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Effect name, such as SoftGlow");
            field
        });
        cx.subscribe(&name, |this, field, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            let text = text.trim().to_string();
            field.update(cx, |field, cx| field.set_text(text, cx));
            this.dirty = true;
            cx.notify();
        })
        .detach();
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self {
            document,
            composition: Composition::default(),
            name,
            dirty: false,
            message: None,
            sliders: Rc::default(),
            dragging: None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn composition(&self) -> &Composition {
        &self.composition
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn name_field(&self) -> &Entity<TextField> {
        &self.name
    }

    fn dir(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.document
            .read(cx)
            .path()
            .and_then(|p| p.parent())
            .map(|d| d.to_path_buf())
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.message = None;
        cx.notify();
    }

    pub fn add_node(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some((_, node)) = model::library().into_iter().nth(index) {
            self.composition.add(node);
            self.changed(cx);
        }
    }

    pub fn set_number(
        &mut self,
        kind: NodeKind,
        prop: &'static str,
        value: f64,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self.composition.nodes.iter_mut().find(|n| n.kind == kind) {
            node.set(prop, PropValue::Number(value));
            self.changed(cx);
        }
    }

    fn set_color(
        &mut self,
        kind: NodeKind,
        prop: &'static str,
        color: u32,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self.composition.nodes.iter_mut().find(|n| n.kind == kind) {
            node.set(prop, PropValue::Color(Rgba::rgb(color)));
            self.changed(cx);
        }
    }

    pub fn toggle(&mut self, kind: NodeKind, cx: &mut Context<Self>) {
        if let Some(node) = self.composition.nodes.iter_mut().find(|n| n.kind == kind) {
            node.enabled = !node.enabled;
            self.changed(cx);
        }
    }

    fn remove(&mut self, kind: NodeKind, cx: &mut Context<Self>) {
        self.composition.remove(kind);
        self.changed(cx);
    }

    pub fn new_effect(&mut self, cx: &mut Context<Self>) {
        self.composition = Composition::default();
        self.name.update(cx, |f, cx| f.set_text("", cx));
        self.dirty = false;
        self.message = None;
        cx.notify();
    }

    pub fn open(&mut self, name: &str, path: &std::path::Path, cx: &mut Context<Self>) {
        match std::fs::read_to_string(path)
            .ok()
            .and_then(|text| Composition::from_qml(&text))
        {
            Some(composition) => {
                self.composition = composition;
                let name = name.to_string();
                self.name.update(cx, |f, cx| f.set_text(name, cx));
                self.dirty = false;
                self.message = None;
            }
            None => self.message = Some((format!("{name} is not an effect."), true)),
        }
        cx.notify();
    }

    /// Writes the effect's file next to the open file and makes it usable there.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let name = self.name.read(cx).text().trim().to_string();
        let fail = |this: &mut Self, text: String, cx: &mut Context<Self>| {
            this.message = Some((text, true));
            cx.notify();
            None
        };
        if !scene::components::is_component_name(&name) {
            return fail(
                self,
                "Name the effect first: a capital letter, then letters and digits.".into(),
                cx,
            );
        }
        if self.composition.nodes.is_empty() {
            return fail(self, "Add a node first.".into(), cx);
        }
        let Some(dir) = self.dir(cx) else {
            return fail(
                self,
                "Save the open file first; effects are kept next to it.".into(),
                cx,
            );
        };
        let path = scene::components::file_of(&dir, &name);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if Composition::from_qml(&text).is_none() {
                return fail(self, format!("{name}.qml exists and is not an effect."), cx);
            }
        }
        let builtin = self
            .document
            .read(cx)
            .scene()
            .types()
            .get(&name)
            .is_some_and(|info| !scene::components::is_component(info));
        if builtin {
            return fail(self, format!("{name} is a Qt type; pick another name."), cx);
        }
        let text = self.composition.to_qml();
        if let Err(err) = std::fs::write(&path, &text) {
            return fail(
                self,
                format!("Could not write {}: {err}", path.display()),
                cx,
            );
        }
        let types = self.document.read(cx).scene().types_arc();
        match SceneDocument::from_qml_with_types(&text, types) {
            Ok(loaded) => {
                let info = scene::components::component_type(&name, &loaded.document);
                self.document
                    .update(cx, |doc, cx| doc.register_component(info, &dir, cx));
            }
            Err(err) => return fail(self, err.to_string(), cx),
        }
        self.dirty = false;
        self.message = Some((format!("Saved {name}.qml"), false));
        cx.notify();
        Some(name)
    }

    /// Saves the effect and puts it over the selected item.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let target = self.document.read(cx).selection().read(cx).primary();
        let Some(target) = target else {
            self.message = Some(("Select the item to apply the effect to.".into(), true));
            cx.notify();
            return;
        };
        let Some(name) = self.save(cx) else { return };
        let result = self.document.update(cx, |doc, cx| {
            let (id, ops) =
                scene::multi_effect::effect_ops(doc.scene(), target, &name, Vec::new())?;
            doc.transact(format!("Apply {name}"), Some(vec![id]), cx, |tx| {
                ops.into_iter().try_for_each(|op| tx.apply(op))
            })
            .map_err(|e| e.to_string())
        });
        self.message = Some(match result {
            Ok(()) => (format!("Applied {name}."), false),
            Err(err) => (err, true),
        });
        cx.notify();
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(key) = self.dragging else { return };
        let Some(bounds) = self.sliders.borrow().get(&key).copied() else {
            return;
        };
        let Some(param) = key.0.params().iter().find(|p| p.prop == key.1) else {
            return;
        };
        let ParamKind::Number(min, max) = param.kind else {
            return;
        };
        let width = f32::from(bounds.size.width).max(1.);
        let t = (f32::from(position.x - bounds.origin.x) / width).clamp(0., 1.) as f64;
        let step = if max - min > 10. { 1. } else { 0.01 };
        let value = ((min + t * (max - min)) / step).round() * step;
        self.set_number(key.0, key.1, value, cx);
    }

    fn preview(&self, window: &mut Window) -> Option<gpui::AnyElement> {
        let text = model::preview_qml(&self.composition, PREVIEW.0, PREVIEW.1);
        let loaded = SceneDocument::from_qml(&text).ok()?;
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
            base_dir: None,
        };
        let eval = Evaluator::with_measure(&loaded.document, None, &measure);
        let mut renderer = SceneRenderer {
            eval: &eval,
            base_dir: None,
            boxes: Vec::new(),
            scale: 1.,
            hidden: Default::default(),
            bare: Default::default(),
            force_visible: None,
        };
        renderer.render_root()
    }

    fn slider(
        &self,
        kind: NodeKind,
        prop: &'static str,
        value: f64,
        min: f64,
        max: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = ((value - min) / (max - min)).clamp(0., 1.) as f32;
        let sliders = self.sliders.clone();
        let id = SharedString::from(format!("effect-slider-{prop}"));
        div()
            .id(gpui::ElementId::Name(id.clone()))
            .debug_selector(move || id.to_string())
            .relative()
            .w(px(130.))
            .h(px(14.))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| {
                        sliders.borrow_mut().insert((kind, prop), bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left_0()
                    .w_full()
                    .h(px(3.))
                    .rounded_sm()
                    .bg(theme::border()),
            )
            .child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left_0()
                    .w(px(130. * t))
                    .h(px(3.))
                    .rounded_sm()
                    .bg(theme::accent()),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(px(130. * t - 5.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(theme::text()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.dragging = Some((kind, prop));
                    this.drag_to(event.position, cx);
                }),
            )
    }

    fn node_card(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let node = &self.composition.nodes[ix];
        let kind = node.kind;
        let enabled = node.enabled;
        let mut rows = div().flex().flex_col().gap_1().px_2().pb_2();
        for param in kind.params() {
            let prop = param.prop;
            let row = div().flex().items_center().gap_2().h(px(18.)).child(
                div()
                    .w(px(70.))
                    .flex_none()
                    .text_color(theme::text_muted())
                    .child(param.label),
            );
            let row = match param.kind {
                ParamKind::Number(min, max) => {
                    let value = node.number(prop);
                    row.child(self.slider(kind, prop, value, min, max, cx))
                        .child(div().w(px(40.)).child(format_number(value)))
                }
                ParamKind::Color => {
                    let current = match node.value(prop) {
                        Some(PropValue::Color(c)) => *c,
                        _ => Rgba::rgb(0),
                    };
                    let mut swatches = div().flex().gap_1();
                    for (i, color) in SWATCHES.into_iter().enumerate() {
                        let on = current == Rgba::rgb(color);
                        swatches = swatches.child(
                            div()
                                .id(SharedString::from(format!("effect-swatch-{prop}-{i}")))
                                .size(px(14.))
                                .rounded_sm()
                                .border_1()
                                .border_color(if on { theme::text() } else { theme::border() })
                                .bg(crate::render::hsla(Rgba::rgb(color)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.set_color(kind, prop, color, cx)
                                })),
                        );
                    }
                    row.child(swatches)
                }
            };
            rows = rows.child(row);
        }
        let toggle_id = SharedString::from(format!("effect-node-toggle-{ix}"));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(260.))
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::header_bg())
            .when(!enabled, |card| card.opacity(0.55))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(theme::ROW_HEIGHT)
                    .child(
                        div()
                            .id(gpui::ElementId::Name(toggle_id.clone()))
                            .debug_selector(move || toggle_id.to_string())
                            .size(px(12.))
                            .rounded_sm()
                            .border_1()
                            .border_color(theme::text_muted())
                            .when(enabled, |b| b.bg(theme::accent()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(kind, cx))),
                    )
                    .child(div().flex_1().child(kind.title()))
                    .child(
                        small_button(
                            SharedString::from(format!("effect-node-remove-{ix}")),
                            "×",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(kind, cx))),
                    ),
            )
            .child(rows)
    }
}

fn format_number(value: f64) -> String {
    if value.abs() >= 10. || value == value.trunc() {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

impl Render for EffectComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The library: every node, greyed when the stack has its kind.
        let mut library = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(170.))
            .gap_1()
            .p_2()
            .border_r_1()
            .border_color(theme::border())
            .child(div().text_color(theme::text_muted()).child("Add node"));
        for (ix, (label, node)) in model::library().into_iter().enumerate() {
            let present = self.composition.has(node.kind);
            let id = SharedString::from(format!("effect-add-{ix}"));
            library = library.child(
                small_button(gpui::ElementId::Name(id.clone()), label, true)
                    .debug_selector(move || id.to_string())
                    .when(present, |b| b.text_color(theme::text_muted()))
                    .on_click(cx.listener(move |this, _, _, cx| this.add_node(ix, cx))),
            );
        }

        let mut stack = div()
            .id("effect-stack")
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .content_start()
            .gap_2()
            .p_2()
            .overflow_y_scroll();
        if self.composition.nodes.is_empty() {
            stack = stack.child(
                div()
                    .w_full()
                    .text_color(theme::text_muted())
                    .whitespace_normal()
                    .child(
                        "Add nodes from the left to build an effect. Nodes apply in \
                         MultiEffect's order: color, then blur, then shadow.",
                    ),
            );
        }
        for ix in 0..self.composition.nodes.len() {
            stack = stack.child(self.node_card(ix, cx));
        }

        // The preview, the effect's name and what to do with it.
        let dir = self.dir(cx);
        let saved = dir.as_deref().map(model::effects_in).unwrap_or_default();
        let current = self.name.read(cx).text().to_string();
        let mut list = div().flex().flex_wrap().gap_1();
        for (ix, (name, path)) in saved.into_iter().enumerate() {
            let on = name == current;
            let id = SharedString::from(format!("effect-open-{ix}"));
            list = list.child(
                small_button(gpui::ElementId::Name(id.clone()), name.clone(), true)
                    .debug_selector(move || id.to_string())
                    .when(on, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(&name, &path, cx))),
            );
        }
        let has_selection = self
            .document
            .read(cx)
            .selection()
            .read(cx)
            .primary()
            .is_some();
        let side = div()
            .id("effect-side")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(PREVIEW.0 as f32 + 16.))
            .gap_1()
            .p_2()
            .border_l_1()
            .border_color(theme::border())
            .child(
                div()
                    .w(px(PREVIEW.0 as f32))
                    .h(px(PREVIEW.1 as f32))
                    .overflow_hidden()
                    .children(self.preview(window)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().h(theme::ROW_HEIGHT).child(self.name.clone()))
                    .when(self.dirty, |row| {
                        row.child(div().text_color(theme::text_muted()).child("•"))
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        small_button("effect-new", "New", true)
                            .debug_selector(|| "effect-new".into())
                            .on_click(cx.listener(|this, _, _, cx| this.new_effect(cx))),
                    )
                    .child(
                        small_button("effect-save", "Save", true)
                            .debug_selector(|| "effect-save".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save(cx);
                            })),
                    )
                    .child(
                        small_button("effect-apply", "Apply to Selected", has_selection)
                            .debug_selector(|| "effect-apply".into())
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
            .children(self.message.as_ref().map(|(text, error)| {
                div()
                    .whitespace_normal()
                    .text_color(if *error {
                        gpui::red()
                    } else {
                        theme::text_muted()
                    })
                    .child(text.clone())
            }))
            .child(list);

        div()
            .flex()
            .size_full()
            .bg(theme::panel_bg())
            .text_xs()
            .text_color(theme::text())
            .child(library)
            .child(stack)
            .child(side)
            .when(self.dragging.is_some(), |root| {
                root.child(track_drag(
                    cx.entity(),
                    |this, position, _, cx| this.drag_to(position, cx),
                    |this, _, cx| {
                        this.dragging = None;
                        cx.notify();
                    },
                ))
            })
    }
}
