//! 2D canvas: the design surface. Draws the scene as QtQuick would (see [`crate::render`]),
//! selects by clicking and moves the selection by dragging.
//!
//! Hit testing uses the evaluated geometry from the last render, not GPUI hitboxes, and
//! respects clipping and z-order.
//!
//! Dropping a component from the library adds it inside the topmost container under the
//! pointer (or the root), with its top-left corner at the drop point.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, Context, Div, Entity, FocusHandle, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Window,
};
use scene::{Evaluator, ItemId, Op, PropValue};

use super::components::DraggedComponent;
use super::assets::AssetDrag;
use super::{panel_header, track_drag};
use crate::commands;
use crate::document::Document;
use crate::render::{GpuiMeasure, ItemBox, SceneRenderer};
use crate::selection::Selection;
use crate::theme;

/// Pixels the pointer must travel before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 3.;

struct Drag {
    start: Point<Pixels>,
    /// Each moved item with its `x` and `y` when the drag began.
    items: Vec<(ItemId, f64, f64)>,
    moved: bool,
}

pub struct Canvas {
    document: Entity<Document>,
    selection: Entity<Selection>,
    /// Visible items in paint order, from the last render. Hit testing walks it backwards.
    boxes: Vec<ItemBox>,
    /// Window position of the scene's top-left corner, captured during prepaint.
    origin: Rc<Cell<Point<Pixels>>>,
    drag: Option<Drag>,
    /// Clicking the canvas focuses it, which commits any property field being edited and
    /// sends Escape to the workspace (to cancel a drag) rather than to that field.
    focus_handle: FocusHandle,
}

fn number(document: &Document, id: ItemId, prop: &str) -> f64 {
    document
        .resolve(id, prop)
        .and_then(|v| v.as_f64())
        .unwrap_or(0.)
}

impl Canvas {
    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            document,
            selection,
            boxes: Vec::new(),
            origin: Rc::new(Cell::new(Point::default())),
            drag: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Adds the item for an asset dropped at the pointer: inside the topmost Item or
    /// Rectangle under it (else the root), placed where it was dropped.
    fn on_asset_drop(&mut self, drag: &AssetDrag, window: &mut Window, cx: &mut Context<Self>) {
        let position = window.mouse_position();
        let origin = self.origin.get();
        let local = (
            f64::from(f32::from(position.x - origin.x)),
            f64::from(f32::from(position.y - origin.y)),
        );
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let target = self
            .boxes
            .iter()
            .rev()
            .filter(|b| b.contains(local))
            .find(|b| {
                scene
                    .item(b.id)
                    .is_some_and(|item| matches!(item.type_name.as_str(), "Item" | "Rectangle"))
            });
        let (parent, x, y) = match target {
            Some(b) => (b.id, local.0 - b.rect.origin.x, local.1 - b.rect.origin.y),
            None => (scene.root(), local.0, local.1),
        };
        window.focus(&self.focus_handle, cx);
        commands::add_asset_item(&self.document, &drag.0, Some(parent), Some((x, y)), cx);
    }

    fn hit_test(&self, position: Point<Pixels>) -> Option<ItemId> {
        let origin = self.origin.get();
        let local = (
            f64::from(f32::from(position.x - origin.x)),
            f64::from(f32::from(position.y - origin.y)),
        );
        self.boxes
            .iter()
            .rev()
            .find(|b| b.contains(local))
            .map(|b| b.id)
    }

    /// Where a component dropped at `position` goes: the topmost item under the pointer
    /// that is a container, or the root, and the drop point in that item's coordinates.
    fn drop_target(&self, position: Point<Pixels>, cx: &gpui::App) -> (ItemId, Point<f64>) {
        let origin = self.origin.get();
        let local = (
            f64::from(f32::from(position.x - origin.x)),
            f64::from(f32::from(position.y - origin.y)),
        );
        let scene = self.document.read(cx).scene();
        let mut target = self.hit_test(position).unwrap_or(scene.root());
        while target != scene.root() && !scene.type_info(target).is_some_and(|info| info.container)
        {
            target = scene
                .item(target)
                .and_then(|item| item.parent)
                .unwrap_or(scene.root());
        }
        // The root's box is the screen, at the scene origin, even if it was not drawn.
        let corner = self
            .boxes
            .iter()
            .find(|b| b.id == target)
            .map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
        (target, Point::new(local.0 - corner.0, local.1 - corner.1))
    }

    fn drop_component(
        &mut self,
        dragged: &DraggedComponent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let (parent, at) = self.drop_target(window.mouse_position(), cx);
        let index = self
            .document
            .read(cx)
            .scene()
            .item(parent)
            .map_or(0, |item| item.children.len());
        commands::insert_component(&self.document, dragged.type_name, parent, index, at, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let hit = self.hit_test(event.position);
        let toggle = event.modifiers.shift || event.modifiers.secondary(cx);
        self.selection.update(cx, |selection, cx| match hit {
            Some(id) if toggle => selection.toggle(id, cx),
            Some(id) if !selection.contains(id) => selection.select(id, cx),
            Some(_) => {}
            None => selection.set(Vec::new(), cx),
        });
        let Some(hit) = hit else { return };
        if !self.selection.read(cx).contains(hit) {
            return;
        }

        // Move every selected item except the root and items whose ancestor also moves.
        let document = self.document.read(cx);
        let scene = document.scene();
        let selected = self.selection.read(cx).items().to_vec();
        let items: Vec<_> = selected
            .iter()
            .copied()
            .filter(|id| *id != scene.root())
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| other != id && scene.is_ancestor_or_self(*other, *id))
            })
            .map(|id| {
                // Start from where the item is drawn, which may come from a binding.
                match self.boxes.iter().find(|b| b.id == id) {
                    Some(b) => (id, b.local.x, b.local.y),
                    None => (id, number(document, id, "x"), number(document, id, "y")),
                }
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let label = match items.as_slice() {
            [(id, ..)] => format!(
                "Move {}",
                scene.item(*id).map_or("item", |item| item.name.as_str())
            ),
            _ => format!("Move {} items", items.len()),
        };
        self.document
            .update(cx, |doc, cx| doc.begin_gesture(label, cx));
        self.drag = Some(Drag {
            start: event.position,
            items,
            moved: false,
        });
        cx.notify();
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        if !self.document.read(cx).gesture_active() {
            // Cancelled with Escape, or ended by another edit.
            self.drag = None;
            cx.notify();
            return;
        }
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let dx = f32::from(position.x - drag.start.x);
        let dy = f32::from(position.y - drag.start.y);
        if !drag.moved && dx.abs().max(dy.abs()) < DRAG_THRESHOLD {
            return;
        }
        drag.moved = true;
        let state = self.document.read(cx).active_state();
        let set = |id, prop: &str, value: f64| Op::SetProp {
            id,
            state,
            prop: prop.into(),
            value: Some(PropValue::Number(value.round())),
        };
        let ops = drag
            .items
            .iter()
            .flat_map(|&(id, x, y)| [set(id, "x", x + dx as f64), set(id, "y", y + dy as f64)])
            .collect();
        let _ = self.document.update(cx, |doc, cx| doc.preview(ops, cx));
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
            cx.notify();
        }
    }
}

impl Render for Canvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let document = self.document.read(cx);
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
        };
        // An enabled timeline's values at the playhead win, as in Document::resolve.
        let eval = Evaluator::with_measure(document.scene(), document.active_state(), &measure)
            .with_timeline(document.timeline(), document.frame());
        let mut renderer = SceneRenderer {
            eval: &eval,
            base_dir: document
                .path()
                .and_then(|path| path.parent())
                .map(|dir| dir.to_path_buf()),
            boxes: Vec::new(),
        };
        let scene = renderer.render_root();
        self.boxes = renderer.boxes;
        let selection = self.selection.read(cx);

        let root_size = eval.geometry(document.scene().root()).size;
        let (width, height) = (root_size.x as f32, root_size.y as f32);
        let outlines: Vec<Div> = self
            .boxes
            .iter()
            .filter(|b| selection.contains(b.id))
            .map(|b| {
                let r = b.rect;
                div()
                    .absolute()
                    .left(px(r.origin.x as f32 - 1.))
                    .top(px(r.origin.y as f32 - 1.))
                    .w(px(r.size.x as f32 + 2.))
                    .h(px(r.size.y as f32 + 2.))
                    .border_2()
                    .border_color(theme::accent())
            })
            .collect();

        let origin = self.origin.clone();
        let screen = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .shadow_lg()
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(scene)
            .children(outlines);

        let root_name = document
            .scene()
            .item(document.scene().root())
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let state_name = document
            .active_state()
            .and_then(|id| document.scene().state(id))
            .map_or("base state".to_string(), |state| {
                format!("state: {}", state.name)
            });

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header(format!(
                "2D  ·  {root_name}  ·  {state_name}  ·  100%"
            )))
            .child(
                div()
                    .id("canvas-surface")
                    .track_focus(&self.focus_handle)
                    .flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .overflow_hidden()
                    .bg(theme::canvas_bg())
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .drag_over::<DraggedComponent>(|surface, _, _, _| {
                        surface.border_2().border_color(theme::accent())
                    })
                    .on_drop(cx.listener(Self::drop_component))
                    .debug_selector(|| "canvas-surface".into())
                    .on_drop(cx.listener(Self::on_asset_drop))
                    .child(screen)
                    .when(self.drag.is_some(), |el| {
                        el.child(track_drag(
                            cx.entity(),
                            Self::on_drag_move,
                            Self::on_drag_end,
                        ))
                    }),
            )
    }
}
