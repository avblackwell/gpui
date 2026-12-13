//! The Gradient section of Properties for a Rectangle: add, remove and pick a preset
//! gradient, switch its orientation, and edit its stops on a bar (click to add a stop,
//! drag a stop to move it, pick its color).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    anchored, deferred, div, linear_color_stop, linear_gradient, prelude::*, px, relative, Bounds,
    Context, Entity, EventEmitter, MouseButton, MouseDownEvent, Pixels, Point, Render,
    Subscription, Window,
};
use scene::eval::{Gradient, GradientKind, GradientStop};
use scene::{Evaluator, Expr, ItemId, Op, Rgba};

use crate::color_picker::{hsla, ColorPicker};
use crate::document::Document;
use crate::graph::capture_bounds;
use crate::panels::{small_button, track_drag};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// Asks Properties to show the color picker at a window position.
pub struct ShowPicker(pub Point<Pixels>);

pub struct GradientEditor {
    document: Entity<Document>,
    color_picker: Entity<ColorPicker>,
    /// The Rectangle shown.
    id: Option<ItemId>,
    /// The selected stop, by its index in the file.
    selected: usize,
    /// The stop being dragged.
    drag: Option<usize>,
    bar: Rc<Cell<Bounds<Pixels>>>,
    position: Option<Entity<TextField>>,
    presets_at: Option<Point<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ShowPicker> for GradientEditor {}

/// A preset: its name, whether it is horizontal, and its stops as `(position, 0xRRGGBB)`.
type Preset = (&'static str, bool, &'static [(f64, u32)]);

/// Named gradients offered by the Presets menu.
pub const PRESETS: &[Preset] = &[
    ("Sunrise", false, &[(0., 0xffd26f), (1., 0xff7a59)]),
    ("Ocean", false, &[(0., 0x2bc0e4), (1., 0x1a4f8b)]),
    ("Mint", true, &[(0., 0xa8e6cf), (1., 0x3eb489)]),
    (
        "Dusk",
        false,
        &[(0., 0x3a1c71), (0.5, 0xd76d77), (1., 0xffaf7b)],
    ),
    ("Steel", false, &[(0., 0xe0e4ea), (1., 0x8a97a8)]),
    ("Night", false, &[(0., 0x232526), (1., 0x414345)]),
    (
        "Rainbow",
        true,
        &[
            (0., 0xff4d4d),
            (0.25, 0xffc94d),
            (0.5, 0x4dff88),
            (0.75, 0x4db8ff),
            (1., 0xb84dff),
        ],
    ),
];

const SHAPES_MODULE: &str = "QtQuick.Shapes";

/// A preset as a gradient.
pub fn preset(index: usize) -> Option<Gradient> {
    let (_, horizontal, stops) = PRESETS.get(index)?;
    Some(Gradient {
        horizontal: *horizontal,
        kind: Default::default(),
        stops: stops
            .iter()
            .map(|(position, color)| stop(*position, Rgba::rgb(*color)))
            .collect(),
    })
}

/// A stop with a literal position and color.
pub fn stop(position: f64, color: Rgba) -> GradientStop {
    GradientStop {
        position: Expr::new(number_text(position)),
        color: Expr::new(format!("\"{}\"", color.to_hex())),
    }
}

fn number_text(n: f64) -> String {
    scene::PropValue::Number((n * 1000.).round() / 1000.).display()
}

/// The color at `t` of stops sorted by position.
pub fn color_at(stops: &[(f64, Rgba)], t: f64) -> Rgba {
    let Some(first) = stops.first() else {
        return Rgba::rgb(0xffffff);
    };
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if t <= b {
            let f = if b > a {
                ((t - a) / (b - a)) as f32
            } else {
                1.
            };
            let mix = |x: f32, y: f32| x + (y - x) * f;
            return Rgba {
                r: mix(ca.r, cb.r),
                g: mix(ca.g, cb.g),
                b: mix(ca.b, cb.b),
                a: mix(ca.a, cb.a),
            };
        }
    }
    stops[stops.len() - 1].1
}

/// The two-color pieces that draw sorted stops from 0 to 1: `(start, end, from, to)`.
pub fn segments(stops: &[(f64, Rgba)]) -> Vec<(f64, f64, Rgba, Rgba)> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Vec::new();
    };
    let mut points = vec![(0., first.1)];
    points.extend(stops.iter().copied());
    points.push((1., last.1));
    points
        .windows(2)
        .filter(|pair| pair[1].0 > pair[0].0)
        .map(|pair| (pair[0].0, pair[1].0, pair[0].1, pair[1].1))
        .collect()
}

/// Which way a gradient runs, as the editor offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Vertical,
    Horizontal,
    Radial,
    Conical,
}

impl Shape {
    pub fn of(gradient: &Gradient) -> Shape {
        match &gradient.kind {
            GradientKind::Plain if gradient.horizontal => Shape::Horizontal,
            GradientKind::Plain => Shape::Vertical,
            GradientKind::Linear { y1, y2, .. } if y1 == y2 => Shape::Horizontal,
            GradientKind::Linear { .. } => Shape::Vertical,
            GradientKind::Radial { .. } => Shape::Radial,
            GradientKind::Conical { .. } => Shape::Conical,
        }
    }
}

/// `gradient` reshaped to run `shape`'s way. A Rectangle takes a plain `Gradient`; a
/// Studio Components shape (`for_shape`) takes a Qt Quick Shapes one, whose geometry is
/// written as numbers for a `w` by `h` item, as Qt Design Studio does.
pub fn reshape(mut gradient: Gradient, shape: Shape, for_shape: bool, w: f64, h: f64) -> Gradient {
    let n = |v: f64| Expr::new(number_text(v));
    gradient.horizontal = shape == Shape::Horizontal;
    gradient.kind = match (for_shape, shape) {
        (false, _) => GradientKind::Plain,
        (true, Shape::Vertical) => GradientKind::Linear {
            x1: n(0.),
            y1: n(0.),
            x2: n(0.),
            y2: n(h),
        },
        (true, Shape::Horizontal) => GradientKind::Linear {
            x1: n(0.),
            y1: n(0.),
            x2: n(w),
            y2: n(0.),
        },
        (true, Shape::Radial) => GradientKind::Radial {
            center_x: n(w / 2.),
            center_y: n(h / 2.),
            center_radius: n(w.max(h) / 2.),
        },
        (true, Shape::Conical) => GradientKind::Conical {
            center_x: n(w / 2.),
            center_y: n(h / 2.),
            angle: n(0.),
        },
    };
    gradient
}

/// The default gradient for a Rectangle of `color`: the color fading to a darker shade.
pub fn starting_gradient(color: Rgba) -> Gradient {
    let darker = Rgba {
        r: color.r * 0.6,
        g: color.g * 0.6,
        b: color.b * 0.6,
        a: color.a,
    };
    Gradient {
        horizontal: false,
        kind: Default::default(),
        stops: vec![stop(0., color), stop(1., darker)],
    }
}

/// Draws sorted stops as a horizontal or vertical strip of two-color pieces filling the
/// parent, which must be positioned.
pub fn strip(stops: &[(f64, Rgba)], horizontal: bool) -> Vec<gpui::Div> {
    segments(stops)
        .into_iter()
        .map(|(start, end, from, to)| {
            let piece = div().absolute().bg(linear_gradient(
                if horizontal { 90. } else { 180. },
                linear_color_stop(hsla(from), 0.),
                linear_color_stop(hsla(to), 1.),
            ));
            if horizontal {
                piece
                    .top_0()
                    .bottom_0()
                    .left(relative(start as f32))
                    .w(relative((end - start) as f32))
            } else {
                piece
                    .left_0()
                    .right_0()
                    .top(relative(start as f32))
                    .h(relative((end - start) as f32))
            }
        })
        .collect()
}

impl GradientEditor {
    pub fn new(
        document: Entity<Document>,
        color_picker: Entity<ColorPicker>,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&document, |_, _, cx| cx.notify());
        Self {
            document,
            color_picker,
            id: None,
            selected: 0,
            drag: None,
            bar: Rc::default(),
            position: None,
            presets_at: None,
            _subscriptions: vec![observe],
        }
    }

    /// Shows the gradient of `id`.
    pub fn show(&mut self, id: ItemId) {
        if self.id != Some(id) {
            self.id = Some(id);
            self.selected = 0;
            self.drag = None;
            self.presets_at = None;
        }
    }

    fn gradient(&self, cx: &gpui::App) -> Option<Gradient> {
        self.document
            .read(cx)
            .scene()
            .file_gradient(self.id?)
            .cloned()
    }

    /// Each stop as `(file index, position, color)`, evaluated.
    fn evaluated(&self, cx: &gpui::App) -> Vec<(usize, f64, Rgba)> {
        let Some(id) = self.id else { return Vec::new() };
        let doc = self.document.read(cx).scene();
        let Some(gradient) = doc.file_gradient(id) else {
            return Vec::new();
        };
        let eval = Evaluator::new(doc, None);
        gradient
            .stops
            .iter()
            .enumerate()
            .map(|(ix, stop)| {
                let position = eval
                    .eval(id, &stop.position.source)
                    .as_number()
                    .unwrap_or(0.)
                    .clamp(0., 1.);
                let color = eval
                    .eval(id, &stop.color.source)
                    .to_color()
                    .unwrap_or(Rgba::rgb(0x000000));
                (ix, position, color)
            })
            .collect()
    }

    /// Sets the gradient as one undo step. Setting one replaces a gradient binding the
    /// file had, such as a preset name.
    fn set(&mut self, label: &str, gradient: Option<Gradient>, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        // A shape's gradient keeps its kind, or becomes a Qt Quick Shapes one.
        let gradient = gradient.map(|g| match self.shape_size(cx) {
            Some((w, h)) if g.kind == GradientKind::Plain => {
                let shape = self
                    .gradient(cx)
                    .filter(|old| old.kind != GradientKind::Plain)
                    .map_or(Shape::of(&g), |old| Shape::of(&old));
                reshape(g, shape, true, w, h)
            }
            _ => g,
        });
        self.document.update(cx, |doc, cx| {
            let binding = doc.scene().file_binding(id, "gradient").is_some();
            let needs_import = gradient
                .as_ref()
                .is_some_and(|g| g.kind != GradientKind::Plain)
                && !doc.scene().has_import(SHAPES_MODULE);
            let _ = doc.transact(label.to_string(), None, cx, |tx| {
                if needs_import {
                    tx.apply(Op::AddImport {
                        module: SHAPES_MODULE.into(),
                    })?;
                }
                if binding && gradient.is_some() {
                    tx.apply(Op::SetFileBinding {
                        id,
                        name: "gradient".into(),
                        value: None,
                    })?;
                }
                tx.apply(Op::SetGradient { id, gradient })
            });
        });
        cx.notify();
    }

    /// For a Studio Components shape, its size; `None` for a Rectangle.
    fn shape_size(&self, cx: &gpui::App) -> Option<(f64, f64)> {
        let id = self.id?;
        let doc = self.document.read(cx).scene();
        if !scene::studio_shapes::is_shape(&doc.item(id)?.type_name) {
            return None;
        }
        let size = Evaluator::new(doc, None).geometry(id).size;
        Some((size.x, size.y))
    }

    /// Makes the gradient run `shape`'s way.
    fn set_shape(&mut self, shape: Shape, cx: &mut Context<Self>) {
        let Some(gradient) = self.gradient(cx) else {
            return;
        };
        let (for_shape, (w, h)) = match self.shape_size(cx) {
            Some(size) => (true, size),
            None => (false, (0., 0.)),
        };
        let gradient = reshape(gradient, shape, for_shape, w, h);
        self.set("Set gradient shape", Some(gradient), cx);
    }

    fn edit(&mut self, label: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut Gradient)) {
        let Some(mut gradient) = self.gradient(cx) else {
            return;
        };
        change(&mut gradient);
        self.set(label, Some(gradient), cx);
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        let color = self
            .document
            .read(cx)
            .resolve(
                id,
                if self.shape_size(cx).is_some() {
                    "fillColor"
                } else {
                    "color"
                },
            )
            .and_then(|v| v.as_color())
            .unwrap_or(Rgba::rgb(0xffffff));
        self.selected = 0;
        self.set("Add gradient", Some(starting_gradient(color)), cx);
    }

    /// Adds a stop at `t` with the color the gradient has there.
    fn add_stop(&mut self, t: f64, cx: &mut Context<Self>) {
        let mut sorted: Vec<(f64, Rgba)> = self
            .evaluated(cx)
            .into_iter()
            .map(|(_, p, c)| (p, c))
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let color = color_at(&sorted, t);
        let mut index = 0;
        self.edit("Add gradient stop", cx, |g| {
            g.stops.push(stop(t, color));
            index = g.stops.len() - 1;
        });
        self.selected = index;
    }

    fn remove_stop(&mut self, cx: &mut Context<Self>) {
        let index = self.selected;
        self.edit("Remove gradient stop", cx, |g| {
            if g.stops.len() > 2 && index < g.stops.len() {
                g.stops.remove(index);
            }
        });
        self.selected = index.saturating_sub(1);
    }

    fn fraction(&self, position: Point<Pixels>) -> f64 {
        let bounds = self.bar.get();
        let width = f32::from(bounds.size.width);
        if width <= 0. {
            return 0.;
        }
        let t = (f32::from(position.x - bounds.origin.x) / width).clamp(0., 1.) as f64;
        (t * 100.).round() / 100.
    }

    fn stop_ops(&self, index: usize, t: f64, cx: &gpui::App) -> Vec<Op> {
        let (Some(id), Some(mut gradient)) = (self.id, self.gradient(cx)) else {
            return Vec::new();
        };
        let Some(stop) = gradient.stops.get_mut(index) else {
            return Vec::new();
        };
        stop.position = Expr::new(number_text(t));
        vec![Op::SetGradient {
            id,
            gradient: Some(gradient),
        }]
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.drag else { return };
        let ops = self.stop_ops(index, self.fraction(position), cx);
        let _ = self.document.update(cx, |doc, cx| doc.preview(ops, cx));
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
        }
        cx.notify();
    }

    fn commit_position(&mut self, text: &str, cx: &mut Context<Self>) {
        let index = self.selected;
        match text.trim().parse::<f64>() {
            Ok(t) if (0. ..=1.).contains(&t) => {
                let ops = self.stop_ops(index, t, cx);
                self.document.update(cx, |doc, cx| {
                    let _ = doc.transact("Move gradient stop", None, cx, |tx| {
                        ops.into_iter().try_for_each(|op| tx.apply(op))
                    });
                });
            }
            _ => self.document.update(cx, |doc, cx| {
                doc.report_error("A stop position is a number from 0 to 1", cx)
            }),
        }
        cx.notify();
    }

    fn presets_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .id("gradient-presets")
            .min_w(px(150.))
            .py_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.presets_at = None;
                cx.notify();
            }));
        for (ix, (name, horizontal, _)) in PRESETS.iter().enumerate() {
            let gradient = preset(ix).unwrap_or_else(|| starting_gradient(Rgba::rgb(0xffffff)));
            let sorted: Vec<(f64, Rgba)> = PRESETS[ix]
                .2
                .iter()
                .map(|(p, c)| (*p, Rgba::rgb(*c)))
                .collect();
            menu = menu.child(
                div()
                    .id(("gradient-preset", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::selection()))
                    .child(
                        div()
                            .relative()
                            .w(px(40.))
                            .h(px(14.))
                            .rounded_sm()
                            .overflow_hidden()
                            .children(strip(&sorted, *horizontal)),
                    )
                    .child(*name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.presets_at = None;
                        this.selected = 0;
                        this.set("Apply gradient preset", Some(gradient.clone()), cx);
                    })),
            );
        }
        menu
    }
}

impl Render for GradientEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(theme::ROW_HEIGHT)
                .text_xs()
        };
        let presets_button = small_button("gradient-presets-button", "Presets ▾", true).on_click(
            cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                this.presets_at = Some(event.position());
                cx.notify();
            }),
        );
        let popup = self.presets_at.map(|at| {
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window()
                    .child(self.presets_menu(cx)),
            )
            .with_priority(2)
        });
        let root = div().flex().flex_col().children(popup);
        let Some(gradient) = self.gradient(cx) else {
            let binding = self.id.and_then(|id| {
                self.document
                    .read(cx)
                    .scene()
                    .file_binding(id, "gradient")
                    .map(|e| e.source.clone())
            });
            return root
                .child(
                    row()
                        .child(
                            small_button("gradient-add", "Add Gradient", true)
                                .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                        )
                        .child(presets_button),
                )
                .children(binding.map(|source| {
                    row().text_color(theme::text_muted()).child(format!(
                        "Set in the file as {source}; adding a gradient replaces it"
                    ))
                }));
        };

        let stops = self.evaluated(cx);
        self.selected = self.selected.min(gradient.stops.len().saturating_sub(1));
        let mut sorted: Vec<(f64, Rgba)> = stops.iter().map(|(_, p, c)| (*p, *c)).collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let selected = stops.get(self.selected).copied();

        // The position field follows the selected stop unless it is being typed in.
        let shown = selected.map(|(_, p, _)| number_text(p)).unwrap_or_default();
        let position = match &self.position {
            Some(field) => field.clone(),
            None => {
                let field = cx.new(|cx| TextField::new(shown.clone(), window, cx));
                self._subscriptions.push(cx.subscribe(
                    &field,
                    |this, _, event: &TextFieldEvent, cx| {
                        let TextFieldEvent::Commit(text) = event;
                        this.commit_position(text, cx);
                    },
                ));
                self.position = Some(field.clone());
                field
            }
        };
        if !position.read(cx).is_dirty() && position.read(cx).text() != shown {
            position.update(cx, |field, cx| field.set_text(shown, cx));
        }

        let current = Shape::of(&gradient);
        let is_shape = self.shape_size(cx).is_some();
        let orientation = |label: &'static str, on: bool| {
            div()
                .id(label)
                .px_1()
                .h(px(18.))
                .flex()
                .items_center()
                .rounded_sm()
                .border_1()
                .border_color(if on { theme::accent() } else { theme::border() })
                .bg(if on {
                    theme::selection()
                } else {
                    theme::field_bg()
                })
                .text_color(if on {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .cursor_pointer()
                .child(label)
        };
        let mut header = row().flex_wrap().h_auto().py_1();
        let shapes: &[(&'static str, Shape)] = if is_shape {
            &[
                ("Vertical", Shape::Vertical),
                ("Horizontal", Shape::Horizontal),
                ("Radial", Shape::Radial),
                ("Conical", Shape::Conical),
            ]
        } else {
            &[
                ("Vertical", Shape::Vertical),
                ("Horizontal", Shape::Horizontal),
            ]
        };
        for &(label, shape) in shapes {
            header = header.child(
                orientation(label, current == shape)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_shape(shape, cx))),
            );
        }
        let header = header.child(presets_button).child(
            small_button("gradient-remove", "Remove", true)
                .on_click(cx.listener(|this, _, _, cx| this.set("Remove gradient", None, cx))),
        );

        let bar = div()
            .id("gradient-bar")
            .relative()
            .mx_3()
            .h(px(20.))
            .rounded_sm()
            .overflow_hidden()
            .border_1()
            .border_color(theme::border())
            .cursor_crosshair()
            .child(capture_bounds(self.bar.clone()))
            .children(strip(&sorted, true))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let t = this.fraction(event.position);
                    this.add_stop(t, cx);
                }),
            );
        let handles = div()
            .relative()
            .mx_3()
            .h(px(14.))
            .children(stops.iter().map(|(ix, t, color)| {
                let ix = *ix;
                let on = ix == self.selected;
                div()
                    .id(("gradient-stop", ix))
                    .absolute()
                    .top_0()
                    .left(relative(*t as f32))
                    .ml(px(-6.))
                    .size(px(12.))
                    .rounded_sm()
                    .border_2()
                    .border_color(if on { theme::accent() } else { theme::border() })
                    .bg(hsla(*color))
                    .cursor_ew_resize()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.selected = ix;
                            this.drag = Some(ix);
                            this.document
                                .update(cx, |doc, cx| doc.begin_gesture("Move gradient stop", cx));
                            cx.notify();
                        }),
                    )
            }));

        let caption = |text: String| {
            div()
                .w(px(50.))
                .flex_none()
                .whitespace_nowrap()
                .text_color(theme::text_muted())
                .child(text)
        };
        let stop_row = selected.map(|(ix, _, color)| {
            let count = gradient.stops.len();
            row()
                .child(caption(format!("Stop {}/{count}", ix + 1)))
                .child(div().w(px(50.)).h(px(18.)).child(position.clone()))
                .child(
                    div()
                        .id("gradient-stop-color")
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(theme::text())
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(14.))
                                .rounded_sm()
                                .border_1()
                                .border_color(theme::border())
                                .bg(hsla(color)),
                        )
                        .child(color.to_hex())
                        .on_click(cx.listener(
                            move |this, event: &gpui::ClickEvent, window, cx| {
                                let Some(id) = this.id else { return };
                                this.color_picker
                                    .update(cx, |picker, cx| picker.open_stop(id, ix, window, cx));
                                cx.emit(ShowPicker(event.position()));
                            },
                        )),
                )
                .child(
                    small_button("gradient-stop-remove", "Remove stop", count > 2).when(
                        count > 2,
                        |button| {
                            button.on_click(cx.listener(|this, _, _, cx| this.remove_stop(cx)))
                        },
                    ),
                )
        });

        root.child(header)
            .child(bar)
            .child(handles)
            .children(stop_row)
            .child(
                row()
                    .text_color(theme::text_muted())
                    .child("Click to add a stop, drag one to move it"),
            )
            .when(self.drag.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_drag_move,
                    Self::on_drag_end,
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_between_stops_are_mixed() {
        let stops = [(0.2, Rgba::rgb(0x000000)), (0.6, Rgba::rgb(0xffffff))];
        assert_eq!(color_at(&stops, 0.), Rgba::rgb(0x000000));
        assert_eq!(color_at(&stops, 1.), Rgba::rgb(0xffffff));
        let mid = color_at(&stops, 0.4);
        assert!((mid.r - 0.5).abs() < 1e-6 && (mid.g - 0.5).abs() < 1e-6);
    }

    #[test]
    fn segments_cover_the_whole_strip() {
        let stops = [
            (0.25, Rgba::rgb(0xff0000)),
            (0.5, Rgba::rgb(0x00ff00)),
            (0.5, Rgba::rgb(0x0000ff)),
        ];
        let pieces = segments(&stops);
        assert_eq!(pieces.len(), 3);
        assert_eq!((pieces[0].0, pieces[0].1), (0., 0.25));
        assert_eq!((pieces[1].0, pieces[1].1), (0.25, 0.5));
        assert_eq!((pieces[2].0, pieces[2].1), (0.5, 1.));
        assert_eq!(pieces[2].2, Rgba::rgb(0x0000ff));
    }

    #[test]
    fn presets_and_new_stops_are_literal() {
        let gradient = preset(0).unwrap();
        assert_eq!(gradient.stops[0].position.source, "0");
        assert_eq!(gradient.stops[1].color.source, "\"#ff7a59\"");
        assert_eq!(stop(0.3333, Rgba::rgb(0)).position.source, "0.333");
        assert!(PRESETS.iter().all(|(_, _, stops)| stops.len() >= 2));
    }

    #[gpui::test]
    fn shapes_take_linear_radial_and_conical_gradients(cx: &mut gpui::TestAppContext) {
        use crate::selection::Selection;
        use gpui::AppContext as _;
        let qml = "import QtQuick\nimport QtQuick.Studio.Components\n\nItem {\n    id: root\n    RectangleItem {\n        id: card\n        width: 200\n        height: 100\n        fillColor: \"#ff0000\"\n    }\n}\n";
        let document = cx.new(|cx| {
            let selection = cx.new(|_| Selection::default());
            Document::new(
                scene::SceneDocument::from_qml(qml).unwrap().document,
                selection,
            )
        });
        let picker = cx.new(|_| ColorPicker::new(document.clone()));
        let editor = cx.new(|cx| GradientEditor::new(document.clone(), picker, cx));
        let card = document.read_with(cx, |doc, _| doc.scene().find_by_name("card").unwrap().id);
        editor.update(cx, |editor, cx| {
            editor.show(card);
            editor.add(cx);
        });
        document.read_with(cx, |doc, _| {
            let g = doc.scene().file_gradient(card).unwrap();
            assert_eq!(Shape::of(g), Shape::Vertical);
            assert!(
                matches!(g.kind, GradientKind::Linear { .. }),
                "{:?}",
                g.kind
            );
            assert_eq!(
                g.stops[0].color.source, "\"#ff0000\"",
                "from the fill colour"
            );
            assert!(doc.scene().has_import("QtQuick.Shapes"));
        });
        editor.update(cx, |editor, cx| editor.set_shape(Shape::Radial, cx));
        document.read_with(cx, |doc, _| {
            let qml = doc.scene().to_qml();
            assert!(qml.contains("gradient: RadialGradient {"), "{qml}");
            assert!(qml.contains("centerX: 100\n"), "{qml}");
            assert!(qml.contains("centerRadius: 100\n"), "{qml}");
            assert!(qml.contains("import QtQuick.Shapes"), "{qml}");
        });
        // A preset keeps the shape's kind.
        editor.update(cx, |editor, cx| {
            editor.set("Apply gradient preset", preset(0), cx)
        });
        document.read_with(cx, |doc, _| {
            let g = doc.scene().file_gradient(card).unwrap();
            assert_eq!(Shape::of(g), Shape::Radial);
        });
        editor.update(cx, |editor, cx| editor.set_shape(Shape::Conical, cx));
        document.read_with(cx, |doc, _| {
            assert!(doc.scene().to_qml().contains("gradient: ConicalGradient {"));
        });
        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            assert_eq!(
                Shape::of(doc.scene().file_gradient(card).unwrap()),
                Shape::Radial
            )
        });
    }
}
