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
use scene::eval::{Gradient, GradientStop};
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

/// A preset as a gradient.
pub fn preset(index: usize) -> Option<Gradient> {
    let (_, horizontal, stops) = PRESETS.get(index)?;
    Some(Gradient {
        horizontal: *horizontal,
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
        self.document.update(cx, |doc, cx| {
            let binding = doc.scene().file_binding(id, "gradient").is_some();
            let _ = doc.transact(label.to_string(), None, cx, |tx| {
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
            .resolve(id, "color")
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

        let horizontal = gradient.horizontal;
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
        let header = row()
            .child(
                orientation("Vertical", !horizontal).on_click(cx.listener(|this, _, _, cx| {
                    this.edit("Set gradient orientation", cx, |g| g.horizontal = false)
                })),
            )
            .child(
                orientation("Horizontal", horizontal).on_click(cx.listener(|this, _, _, cx| {
                    this.edit("Set gradient orientation", cx, |g| g.horizontal = true)
                })),
            )
            .child(presets_button)
            .child(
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
}
