//! 2D canvas: the design surface. Shows each item as a simple box at its document
//! geometry, selects by clicking and moves the selection by dragging.
//!
//! Drawing is deliberately basic for now (no layouts, images or clipping). Hit testing
//! uses document geometry, not GPUI hitboxes.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, rgb, Context, Div, Entity, FocusHandle, FontWeight, Hsla,
    IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Render, Window,
};
use scene::{ItemId, Op, PropValue};

use super::{panel_header, track_drag};
use crate::document::Document;
use crate::selection::Selection;
use crate::theme;

/// Pixels the pointer must travel before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 3.;

/// An item's resolved box in scene coordinates (relative to the root's top-left).
#[derive(Clone, Copy, Debug)]
struct ItemBox {
    id: ItemId,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl ItemBox {
    fn contains(&self, p: (f64, f64)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.width && p.1 >= self.y && p.1 < self.y + self.height
    }
}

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

fn color(document: &Document, id: ItemId, prop: &str) -> Option<Hsla> {
    let c = document.resolve(id, prop)?.as_color()?;
    Some(
        gpui::Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
        .into(),
    )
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

    /// Resolves every visible item's box, parents before children.
    fn layout(document: &Document) -> Vec<ItemBox> {
        let scene = document.scene();
        let mut boxes = Vec::new();
        let mut stack = vec![(scene.root(), 0., 0.)];
        while let Some((id, parent_x, parent_y)) = stack.pop() {
            let Some(item) = scene.item(id) else { continue };
            if !document
                .resolve(id, "visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
            {
                continue;
            }
            // The root is drawn at the origin; everything else is relative to its parent.
            let (x, y) = if id == scene.root() {
                (0., 0.)
            } else {
                (
                    parent_x + number(document, id, "x"),
                    parent_y + number(document, id, "y"),
                )
            };
            boxes.push(ItemBox {
                id,
                x,
                y,
                width: number(document, id, "width").max(0.),
                height: number(document, id, "height").max(0.),
            });
            stack.extend(item.children.iter().rev().map(|child| (*child, x, y)));
        }
        boxes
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
            .map(|id| (id, number(document, id, "x"), number(document, id, "y")))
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

/// A simple stand-in drawing of one item, by type.
fn item_element(document: &Document, b: &ItemBox) -> Option<Div> {
    let item = document.scene().item(b.id)?;
    let text = |prop: &str| {
        document
            .resolve(b.id, prop)
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    let base = div()
        .absolute()
        .left(px(b.x as f32))
        .top(px(b.y as f32))
        .w(px(b.width as f32))
        .h(px(b.height as f32))
        .opacity(number(document, b.id, "opacity").clamp(0., 1.) as f32)
        .overflow_hidden();
    let centered = |el: Div| el.flex().items_center().justify_center();
    Some(match item.type_name.as_str() {
        "Rectangle" => {
            let border = number(document, b.id, "border.width") as f32;
            base.bg(color(document, b.id, "color").unwrap_or(gpui::white()))
                .rounded(px(number(document, b.id, "radius") as f32))
                .when(border > 0., |el| {
                    el.border(px(border)).border_color(
                        color(document, b.id, "border.color").unwrap_or(gpui::black()),
                    )
                })
        }
        "Text" => {
            let size = number(document, b.id, "font.pixelSize").max(1.) as f32;
            let bold = document
                .resolve(b.id, "font.bold")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let align = text("horizontalAlignment");
            base.flex()
                .items_center()
                .when(align == "AlignHCenter", |el| el.justify_center())
                .when(align == "AlignRight", |el| el.justify_end())
                .text_size(px(size))
                .when(bold, |el| el.font_weight(FontWeight::BOLD))
                .text_color(color(document, b.id, "color").unwrap_or(gpui::black()))
                .child(text("text"))
        }
        "Image" => centered(base)
            .bg(rgb(0xd0d0d0))
            .text_size(px(10.))
            .text_color(rgb(0x606060))
            .child("IMG"),
        "Button" => centered(base)
            .bg(rgb(0x2d9cdb))
            .rounded_sm()
            .text_sm()
            .text_color(gpui::white())
            .child(text("text")),
        "TextField" => {
            let value = text("text");
            let (label, label_color) = if value.is_empty() {
                (text("placeholderText"), rgb(0x909090))
            } else {
                (value, rgb(0x202020))
            };
            base.flex()
                .items_center()
                .px_2()
                .bg(gpui::white())
                .border_1()
                .border_color(rgb(0xb0b0b0))
                .text_sm()
                .text_color(label_color)
                .child(label)
        }
        // Containers such as Item, Row and Column draw nothing themselves.
        _ => return None,
    })
}

impl Render for Canvas {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let document = self.document.read(cx);
        self.boxes = Self::layout(document);
        let selection = self.selection.read(cx);

        let root_box = self.boxes.first().copied();
        let (width, height) = root_box.map_or((0., 0.), |b| (b.width as f32, b.height as f32));
        let items: Vec<Div> = self
            .boxes
            .iter()
            .filter_map(|b| item_element(document, b))
            .collect();
        let outlines: Vec<Div> = self
            .boxes
            .iter()
            .filter(|b| selection.contains(b.id))
            .map(|b| {
                div()
                    .absolute()
                    .left(px(b.x as f32 - 1.))
                    .top(px(b.y as f32 - 1.))
                    .w(px(b.width as f32 + 2.))
                    .h(px(b.height as f32 + 2.))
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
            .children(items)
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
