//! The color picker popup for color properties: a saturation and value square, hue and
//! alpha bars, a hex field, standard swatches and recently used colors. Dragging previews
//! the color live and is one undo step; picking a swatch or typing a hex value applies at
//! once. With several items selected it sets them all.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, Bounds, Context, Entity, Hsla,
    IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription,
    Window,
};
use scene::{ItemId, Op, PropValue, Rgba};

use crate::document::Document;
use crate::graph::capture_bounds;
use crate::panels::track_drag;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// Hue in degrees, saturation, value and alpha in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsva {
    pub h: f32,
    pub s: f32,
    pub v: f32,
    pub a: f32,
}

impl Hsva {
    pub fn from_rgba(c: Rgba) -> Self {
        let max = c.r.max(c.g).max(c.b);
        let min = c.r.min(c.g).min(c.b);
        let d = max - min;
        let h = if d == 0. {
            0.
        } else if max == c.r {
            60. * ((c.g - c.b) / d).rem_euclid(6.)
        } else if max == c.g {
            60. * ((c.b - c.r) / d + 2.)
        } else {
            60. * ((c.r - c.g) / d + 4.)
        };
        Hsva {
            h,
            s: if max == 0. { 0. } else { d / max },
            v: max,
            a: c.a,
        }
    }

    pub fn to_rgba(self) -> Rgba {
        let c = self.v * self.s;
        let h = (self.h.rem_euclid(360.)) / 60.;
        let x = c * (1. - (h.rem_euclid(2.) - 1.).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.),
            1 => (x, c, 0.),
            2 => (0., c, x),
            3 => (0., x, c),
            4 => (x, 0., c),
            _ => (c, 0., x),
        };
        let m = self.v - c;
        Rgba {
            r: r + m,
            g: g + m,
            b: b + m,
            a: self.a,
        }
    }
}

pub fn hsla(c: Rgba) -> Hsla {
    Hsla::from(gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    })
}

/// Swatches offered in every picker.
const STANDARD: [u32; 16] = [
    0x000000, 0x404040, 0x808080, 0xc0c0c0, 0xffffff, 0xe53935, 0xfb8c00, 0xfdd835, 0x43a047,
    0x41cd52, 0x00acc1, 0x1e88e5, 0x3949ab, 0x8e24aa, 0xd81b60, 0x6d4c41,
];

/// What a drag in the picker changes.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Square,
    Hue,
    Alpha,
}

/// What the picker edits.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A color property of the items.
    Props(Vec<ItemId>, String),
    /// The color of one stop of a Rectangle's gradient, by its index in the file.
    Stop(ItemId, usize),
}

impl Target {
    fn label(&self) -> String {
        match self {
            Target::Props(_, prop) => format!("Set {prop}"),
            Target::Stop(..) => "Set gradient stop color".to_string(),
        }
    }
}

pub struct ColorPicker {
    document: Entity<Document>,
    /// What is being edited.
    target: Option<Target>,
    color: Hsva,
    hex: Option<Entity<TextField>>,
    drag: Option<Drag>,
    square: Rc<Cell<Bounds<Pixels>>>,
    hue: Rc<Cell<Bounds<Pixels>>>,
    alpha: Rc<Cell<Bounds<Pixels>>>,
    recent: Vec<Rgba>,
    _hex_subscription: Option<Subscription>,
}

impl ColorPicker {
    pub fn new(document: Entity<Document>) -> Self {
        Self {
            document,
            target: None,
            color: Hsva::from_rgba(Rgba::rgb(0xffffff)),
            hex: None,
            drag: None,
            square: Rc::default(),
            hue: Rc::default(),
            alpha: Rc::default(),
            recent: Vec::new(),
            _hex_subscription: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    pub fn open(
        &mut self,
        ids: Vec<ItemId>,
        prop: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = ids
            .first()
            .and_then(|id| self.document.read(cx).resolve(*id, prop))
            .and_then(|v| v.as_color())
            .unwrap_or(Rgba::rgb(0xffffff));
        self.open_target(Target::Props(ids, prop.to_string()), current, window, cx);
    }

    /// Opens the picker on stop `index` of the gradient of `id`.
    pub fn open_stop(
        &mut self,
        id: ItemId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.document.read(cx).scene();
        let current = doc
            .file_gradient(id)
            .and_then(|g| g.stops.get(index))
            .and_then(|stop| {
                scene::Evaluator::new(doc, None)
                    .eval(id, &stop.color.source)
                    .to_color()
            })
            .unwrap_or(Rgba::rgb(0xffffff));
        self.open_target(Target::Stop(id, index), current, window, cx);
    }

    fn open_target(
        &mut self,
        target: Target,
        current: Rgba,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.color = Hsva::from_rgba(current);
        let hex = cx.new(|cx| TextField::new(current.to_hex(), window, cx));
        self._hex_subscription = Some(cx.subscribe(&hex, |this, _, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            match Rgba::from_hex(text.trim()) {
                Some(color) => this.apply(color, cx),
                None => this.document.update(cx, |doc, cx| {
                    doc.report_error(format!("\"{}\" is not a color", text.trim()), cx)
                }),
            }
        }));
        self.hex = Some(hex);
        self.target = Some(target);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
        }
        self.target = None;
        self.hex = None;
        cx.notify();
    }

    /// The ops that set `color` on the target.
    fn ops(&self, color: Rgba, cx: &Context<Self>) -> Vec<Op> {
        let doc = self.document.read(cx);
        match &self.target {
            None => Vec::new(),
            Some(Target::Props(ids, prop)) => ids
                .iter()
                .map(|id| Op::SetProp {
                    id: *id,
                    state: doc.active_state(),
                    prop: prop.clone(),
                    value: Some(PropValue::Color(color)),
                })
                .collect(),
            Some(Target::Stop(id, index)) => {
                let Some(mut gradient) = doc.scene().file_gradient(*id).cloned() else {
                    return Vec::new();
                };
                let Some(stop) = gradient.stops.get_mut(*index) else {
                    return Vec::new();
                };
                stop.color = scene::Expr::new(format!("\"{}\"", color.to_hex()));
                vec![Op::SetGradient {
                    id: *id,
                    gradient: Some(gradient),
                }]
            }
        }
    }

    /// Sets the color on the target as one undo step.
    fn apply(&mut self, color: Rgba, cx: &mut Context<Self>) {
        self.color = Hsva::from_rgba(color);
        let label = self
            .target
            .as_ref()
            .map_or("Set color".to_string(), Target::label);
        match self.target.clone() {
            None => {}
            Some(Target::Props(ids, prop)) => {
                let edits = ids
                    .into_iter()
                    .map(|id| (id, prop.clone(), Some(PropValue::Color(color))))
                    .collect();
                let _ = self
                    .document
                    .update(cx, |doc, cx| doc.set_props(label, edits, cx));
            }
            Some(Target::Stop(..)) => {
                let ops = self.ops(color, cx);
                let _ = self.document.update(cx, |doc, cx| {
                    doc.transact(label, None, cx, |tx| {
                        ops.into_iter().try_for_each(|op| tx.apply(op))
                    })
                });
            }
        }
        self.remember(color);
        self.show_hex(cx);
        cx.notify();
    }

    fn remember(&mut self, color: Rgba) {
        self.recent.retain(|c| *c != color);
        self.recent.insert(0, color);
        self.recent.truncate(8);
    }

    fn show_hex(&mut self, cx: &mut Context<Self>) {
        let text = self.color.to_rgba().to_hex();
        if let Some(hex) = &self.hex {
            hex.update(cx, |field, cx| field.set_text(text, cx));
        }
    }

    fn begin_drag(&mut self, drag: Drag, position: Point<Pixels>, cx: &mut Context<Self>) {
        let label = self
            .target
            .as_ref()
            .map_or("Set color".to_string(), Target::label);
        self.document
            .update(cx, |doc, cx| doc.begin_gesture(label, cx));
        self.drag = Some(drag);
        self.drag_to(position, cx);
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        let fraction = |bounds: Bounds<Pixels>, horizontal: bool| {
            let (pos, start, len) = if horizontal {
                (position.x, bounds.origin.x, bounds.size.width)
            } else {
                (position.y, bounds.origin.y, bounds.size.height)
            };
            let len = f32::from(len);
            if len <= 0. {
                0.
            } else {
                (f32::from(pos - start) / len).clamp(0., 1.)
            }
        };
        match drag {
            Drag::Square => {
                self.color.s = fraction(self.square.get(), true);
                self.color.v = 1. - fraction(self.square.get(), false);
            }
            Drag::Hue => self.color.h = fraction(self.hue.get(), true) * 360.,
            Drag::Alpha => self.color.a = fraction(self.alpha.get(), true),
        }
        let color = self.color.to_rgba();
        let ops = self.ops(color, cx);
        let _ = self.document.update(cx, |doc, cx| doc.preview(ops, cx));
        self.show_hex(cx);
        cx.notify();
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        self.drag_to(position, cx);
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
            self.remember(self.color.to_rgba());
            cx.notify();
        }
    }

    fn swatch(&self, id: SharedString, color: Rgba, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(id)
            .size(px(16.))
            .rounded_sm()
            .border_1()
            .border_color(theme::border())
            .bg(hsla(color))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.apply(color, cx)))
    }
}

impl Render for ColorPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.target.is_none() {
            return div().into_any_element();
        }
        let color = self.color;
        let pure_hue = hsla(
            Hsva {
                s: 1.,
                v: 1.,
                a: 1.,
                ..color
            }
            .to_rgba(),
        );
        let opaque = hsla(Hsva { a: 1., ..color }.to_rgba());
        let clear = |c: Hsla| Hsla { a: 0., ..c };
        let marker = |left: f32, top: f32| {
            div()
                .absolute()
                .left(px(left - 5.))
                .top(px(top - 5.))
                .size(px(10.))
                .rounded_full()
                .border_2()
                .border_color(gpui::white())
        };
        let square_size = (200., 140.);
        let square = div()
            .id("color-square")
            .relative()
            .w(px(square_size.0))
            .h(px(square_size.1))
            .bg(pure_hue)
            .child(capture_bounds(self.square.clone()))
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(gpui::white(), 0.),
                linear_color_stop(clear(gpui::white()), 1.),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                180.,
                linear_color_stop(clear(gpui::black()), 0.),
                linear_color_stop(gpui::black(), 1.),
            )))
            .child(marker(
                color.s * square_size.0,
                (1. - color.v) * square_size.1,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.begin_drag(Drag::Square, e.position, cx)
                }),
            );
        // The hue bar: six segments, since a gradient has two stops.
        let segments = (0..6).map(|i| {
            let at = |h: f32| {
                hsla(
                    Hsva {
                        h,
                        s: 1.,
                        v: 1.,
                        a: 1.,
                    }
                    .to_rgba(),
                )
            };
            div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(at(i as f32 * 60.), 0.),
                linear_color_stop(at((i + 1) as f32 * 60.), 1.),
            ))
        });
        let bar_width = square_size.0;
        let hue = div()
            .id("color-hue")
            .relative()
            .flex()
            .w(px(bar_width))
            .h(px(12.))
            .children(segments)
            .child(capture_bounds(self.hue.clone()))
            .child(marker(color.h / 360. * bar_width, 6.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.begin_drag(Drag::Hue, e.position, cx)
                }),
            );
        let alpha = div()
            .id("color-alpha")
            .relative()
            .w(px(bar_width))
            .h(px(12.))
            .bg(gpui::rgb(0xcccccc))
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(clear(opaque), 0.),
                linear_color_stop(opaque, 1.),
            )))
            .child(capture_bounds(self.alpha.clone()))
            .child(marker(color.a * bar_width, 6.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.begin_drag(Drag::Alpha, e.position, cx)
                }),
            );
        let standard: Vec<_> = STANDARD
            .iter()
            .enumerate()
            .map(|(i, hex)| {
                self.swatch(
                    SharedString::from(format!("color-std-{i}")),
                    Rgba::rgb(*hex),
                    cx,
                )
                .into_any_element()
            })
            .collect();
        let recent: Vec<_> = self
            .recent
            .clone()
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                self.swatch(SharedString::from(format!("color-recent-{i}")), c, cx)
                    .into_any_element()
            })
            .collect();
        div()
            .id("color-picker")
            .w(px(220.))
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.drag.is_none() {
                    this.close(cx)
                }
            }))
            .child(square)
            .child(hue)
            .child(alpha)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded_sm()
                            .border_1()
                            .border_color(theme::border())
                            .bg(hsla(color.to_rgba())),
                    )
                    .child(div().flex_1().h(px(18.)).children(self.hex.clone()))
                    .child(format!("{:.0}%", color.a * 100.)),
            )
            .child(div().flex().flex_wrap().gap_1().children(standard))
            .when(!recent.is_empty(), |el| {
                el.child(div().text_color(theme::text_muted()).child("Recent"))
                    .child(div().flex().flex_wrap().gap_1().children(recent))
            })
            .when(self.drag.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_drag_move,
                    Self::on_drag_end,
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips() {
        for hex in [0x41cd52, 0xff0000, 0x123456, 0xffffff, 0x000000, 0x8e24aa] {
            let rgba = Rgba::rgb(hex);
            let back = Hsva::from_rgba(rgba).to_rgba();
            assert_eq!(back.to_hex(), rgba.to_hex(), "{hex:06x}");
        }
        let red = Hsva::from_rgba(Rgba::rgb(0xff0000));
        assert_eq!((red.h, red.s, red.v), (0., 1., 1.));
        let half = Hsva { a: 0.5, ..red };
        assert_eq!(half.to_rgba().to_hex(), "#80ff0000");
    }
}
