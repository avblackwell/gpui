//! The easing curve editor: a dialog over the workspace that edits the easing of a
//! timeline keyframe or a transition bar.
//!
//! Pick a preset, or drag the curve's points and handles (double-click the graph to add a
//! point). Curves can be saved to a library shared by every file, typed or pasted as text,
//! and previewed at a duration before they are applied.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    div, point, prelude::*, px, AnyElement, Bounds, Context, CursorStyle, Entity, FontWeight,
    IntoElement, MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription,
    Task, Window,
};
use scene::{
    format_easing, named_types, parse_easing, Easing, EditableCurve, Handle, ItemId, TimelineId,
    TransitionId,
};

use crate::document::Document;
use crate::graph::{capture_bounds, polyline, Axis};
use crate::panels::{small_button, track_drag};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

const GRAPH: f32 = 260.;
/// The graph shows y from this much below 0 to this much above 1, for overshoot.
const MARGIN: f64 = 0.3;

/// What the editor's curve is applied to.
#[derive(Clone, Debug, PartialEq)]
pub enum EasingTarget {
    /// The easing into a keyframe.
    Keyframe {
        timeline: TimelineId,
        target: ItemId,
        property: String,
        frame: f64,
    },
    /// A bar of a transition.
    TransitionBar {
        transition: TransitionId,
        index: usize,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Point(usize),
    Handle(usize, Handle),
}

pub struct EasingEditor {
    document: Entity<Document>,
    target: Option<EasingTarget>,
    easing: Easing,
    curve: EditableCurve,
    selected: Option<usize>,
    grab: Option<Grab>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    text: Option<Entity<TextField>>,
    name: Option<Entity<TextField>>,
    duration: Option<Entity<TextField>>,
    preview_ms: u32,
    saved: Vec<(String, Easing)>,
    progress: Option<f64>,
    playing: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Where saved curves are kept: one `name<TAB>curve` per line.
fn library_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("design-studio").join("easing-curves.txt"))
}

pub fn load_library() -> Vec<(String, Easing)> {
    let Some(text) = library_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    parse_library(&text)
}

pub fn parse_library(text: &str) -> Vec<(String, Easing)> {
    text.lines()
        .filter_map(|line| {
            let (name, curve) = line.split_once('\t')?;
            Some((name.trim().to_string(), parse_easing(curve)?))
        })
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

pub fn format_library(saved: &[(String, Easing)]) -> String {
    saved
        .iter()
        .map(|(name, easing)| {
            format!(
                "{}\t{}\n",
                name.replace(['\t', '\n'], " "),
                format_easing(easing)
            )
        })
        .collect()
}

fn save_library(saved: &[(String, Easing)]) -> std::io::Result<()> {
    let Some(path) = library_path() else {
        return Ok(());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format_library(saved))
}

impl EasingEditor {
    pub fn new(document: Entity<Document>) -> Self {
        Self {
            document,
            target: None,
            easing: Easing::default(),
            curve: EditableCurve::from_easing(&Easing::default()),
            selected: None,
            grab: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            text: None,
            name: None,
            duration: None,
            preview_ms: 1000,
            saved: load_library(),
            progress: None,
            playing: None,
            _subscriptions: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    /// Opens the editor on `target`, starting from its current easing.
    pub fn open(&mut self, target: EasingTarget, cx: &mut Context<Self>) {
        let easing = self.current_easing(&target, cx).unwrap_or_default();
        self.target = Some(target);
        self.set_easing(easing, cx);
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.target = None;
        self.playing = None;
        self.progress = None;
        self.grab = None;
        cx.notify();
    }

    fn current_easing(&self, target: &EasingTarget, cx: &Context<Self>) -> Option<Easing> {
        let scene = self.document.read(cx).scene();
        match target {
            EasingTarget::Keyframe {
                timeline,
                target,
                property,
                frame,
            } => Some(
                scene
                    .timeline(*timeline)?
                    .group(*target, property)?
                    .at(*frame)?
                    .easing
                    .clone(),
            ),
            EasingTarget::TransitionBar { transition, index } => Some(
                scene
                    .transition(*transition)?
                    .animations
                    .get(*index)?
                    .easing
                    .clone(),
            ),
        }
    }

    fn set_easing(&mut self, easing: Easing, cx: &mut Context<Self>) {
        self.curve = EditableCurve::from_easing(&easing);
        self.easing = easing;
        self.selected = None;
        if let Some(text) = &self.text {
            let value = format_easing(&self.easing);
            text.update(cx, |field, cx| field.set_text(value, cx));
        }
        cx.notify();
    }

    /// The curve was edited by hand: it becomes a custom bezier curve.
    fn curve_edited(&mut self, cx: &mut Context<Self>) {
        self.easing = self.curve.to_easing();
        if let Some(text) = &self.text {
            let value = format_easing(&self.easing);
            text.update(cx, |field, cx| {
                if !field.is_dirty() {
                    field.set_text(value, cx)
                }
            });
        }
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let easing = self.easing.clone();
        match target {
            EasingTarget::Keyframe {
                timeline,
                target,
                property,
                frame,
            } => crate::timeline_commands::edit_timeline(
                &self.document,
                timeline,
                "Set keyframe easing",
                |t, _| {
                    if let Some(k) = t.group_mut(target, &property).and_then(|g| {
                        g.keyframes
                            .iter_mut()
                            .find(|k| scene::same_frame(k.frame, frame))
                    }) {
                        k.easing = easing;
                    }
                },
                cx,
            ),
            EasingTarget::TransitionBar { transition, index } => {
                crate::state_commands::edit_transition(
                    &self.document,
                    transition,
                    "Set easing",
                    |t, _| {
                        if let Some(a) = t.animations.get_mut(index) {
                            a.easing = easing;
                        }
                    },
                    cx,
                )
            }
        }
        self.close(cx);
    }

    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_some() {
            return;
        }
        let text = cx.new(|cx| TextField::new(format_easing(&self.easing), window, cx));
        let name = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("name");
            field
        });
        let duration = cx.new(|cx| TextField::new(self.preview_ms.to_string(), window, cx));
        self._subscriptions = vec![
            cx.subscribe(&text, |this, field, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(text) = event;
                match parse_easing(text) {
                    Some(easing) => this.set_easing(easing, cx),
                    None => {
                        this.document.update(cx, |doc, cx| {
                            doc.report_error(
                                format!("\"{}\" is not an easing curve", text.trim()),
                                cx,
                            )
                        });
                        let value = format_easing(&this.easing);
                        field.update(cx, |f, cx| f.set_text(value, cx));
                    }
                }
            }),
            cx.subscribe(&name, |this, field, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(text) = event;
                this.save_current(text.trim(), cx);
                field.update(cx, |f, cx| f.set_text("", cx));
            }),
            cx.subscribe(&duration, |this, field, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(text) = event;
                if let Ok(ms) = text.trim().trim_end_matches("ms").trim().parse::<u32>() {
                    this.preview_ms = ms.clamp(10, 60_000);
                }
                let value = this.preview_ms.to_string();
                field.update(cx, |f, cx| f.set_text(value, cx));
            }),
        ];
        self.text = Some(text);
        self.name = Some(name);
        self.duration = Some(duration);
    }

    fn save_current(&mut self, name: &str, cx: &mut Context<Self>) {
        if name.is_empty() {
            return;
        }
        self.saved.retain(|(n, _)| n != name);
        self.saved.push((name.to_string(), self.easing.clone()));
        if let Err(err) = save_library(&self.saved) {
            self.document.update(cx, |doc, cx| {
                doc.report_error(format!("Could not save the curve library: {err}"), cx)
            });
        }
        cx.notify();
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        let start = Instant::now();
        let duration = f64::from(self.preview_ms);
        self.playing = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let t = start.elapsed().as_secs_f64() * 1000. / duration;
            let done = t >= 1.;
            let ok = this.update(cx, |this, cx| {
                this.progress = (!done).then_some(t);
                if done {
                    this.playing = None;
                }
                cx.notify();
            });
            if done || ok.is_err() {
                break;
            }
        }));
    }

    // The graph.

    fn axes(&self) -> (Axis, Axis) {
        // The graph has a fixed size, so the axes don't wait for its bounds; only the
        // origin, needed to map mouse positions, comes from the last layout.
        let w = GRAPH;
        let h = GRAPH;
        (
            Axis {
                min: 0.,
                max: 1.,
                min_px: 0.,
                max_px: w,
            },
            Axis {
                min: -MARGIN,
                max: 1. + MARGIN,
                min_px: h,
                max_px: 0.,
            },
        )
    }

    fn to_px(&self, (x, y): (f64, f64)) -> Point<Pixels> {
        let (ax, ay) = self.axes();
        point(px(ax.to_px(x)), px(ay.to_px(y)))
    }

    fn to_value(&self, position: Point<Pixels>) -> (f64, f64) {
        let (ax, ay) = self.axes();
        let origin = self.bounds.get().origin;
        (
            ax.to_value(f32::from(position.x - origin.x)),
            ay.to_value(f32::from(position.y - origin.y)),
        )
    }

    fn on_graph_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.click_count >= 2 {
            let (x, _) = self.to_value(event.position);
            if let Some(index) = self.curve.add_point(x) {
                self.selected = Some(index);
                self.curve_edited(cx);
            }
        } else {
            self.selected = None;
            cx.notify();
        }
    }

    fn begin_grab(&mut self, grab: Grab, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if let Grab::Point(index) = grab {
            self.selected = Some(index);
        }
        self.grab = Some(grab);
        cx.notify();
    }

    fn on_grab_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(grab) = self.grab else { return };
        let value = self.to_value(position);
        match grab {
            Grab::Point(index) => self.curve.move_point(index, value),
            Grab::Handle(index, handle) => self.curve.move_handle(index, handle, value),
        }
        self.curve_edited(cx);
    }

    fn on_grab_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.grab = None;
        cx.notify();
    }

    fn graph(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let samples: Vec<Point<Pixels>> = (0..=120)
            .map(|i| {
                let t = f64::from(i) / 120.;
                self.to_px((t, self.easing.value_at(t)))
            })
            .collect();
        let guides = |y: f64| {
            let a = self.to_px((0., y));
            let b = self.to_px((1., y));
            polyline(vec![a, b], theme::border(), 1.)
        };
        let mut layers: Vec<AnyElement> = vec![
            guides(0.).into_any_element(),
            guides(1.).into_any_element(),
            polyline(samples, theme::accent(), 2.).into_any_element(),
        ];
        // Handles of the selected point, or of the ends when nothing is selected.
        let shown: Vec<usize> = match self.selected {
            Some(index) => vec![index],
            None if self.curve.points.len() == 2 => vec![0, 1],
            None => Vec::new(),
        };
        for (index, p) in self.curve.points.iter().enumerate() {
            let at = self.to_px(p.pos);
            if shown.contains(&index) {
                for (handle, pos, valid) in [
                    (Handle::In, p.handle_in, index > 0),
                    (
                        Handle::Out,
                        p.handle_out,
                        index + 1 < self.curve.points.len(),
                    ),
                ] {
                    if !valid {
                        continue;
                    }
                    let h = self.to_px(pos);
                    layers.push(polyline(vec![at, h], theme::text_muted(), 1.).into_any_element());
                    layers.push(
                        div()
                            .id(SharedString::from(format!(
                                "ease-handle-{index}-{handle:?}"
                            )))
                            .absolute()
                            .left(h.x - px(5.))
                            .top(h.y - px(5.))
                            .size(px(10.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::text())
                            .bg(theme::panel_bg())
                            .cursor(CursorStyle::Crosshair)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.begin_grab(Grab::Handle(index, handle), cx)
                                }),
                            )
                            .into_any_element(),
                    );
                }
            }
            let end = index == 0 || index + 1 == self.curve.points.len();
            let selected = self.selected == Some(index);
            layers.push(
                div()
                    .id(SharedString::from(format!("ease-point-{index}")))
                    .absolute()
                    .left(at.x - px(5.))
                    .top(at.y - px(5.))
                    .size(px(10.))
                    .bg(if selected {
                        gpui::white()
                    } else {
                        theme::accent()
                    })
                    .when(!end, |el| {
                        el.cursor(CursorStyle::OpenHand).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.begin_grab(Grab::Point(index), cx)
                            }),
                        )
                    })
                    .when(end, |el| {
                        el.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.selected = Some(index);
                                cx.notify();
                            }),
                        )
                    })
                    .into_any_element(),
            );
        }
        div()
            .id("ease-graph")
            .relative()
            .overflow_hidden()
            .flex_none()
            .w(px(GRAPH))
            .h(px(GRAPH))
            .bg(theme::field_bg())
            .border_1()
            .border_color(theme::border())
            .child(capture_bounds(self.bounds.clone()))
            .children(layers)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_graph_down))
    }
}

impl Render for EasingEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(target) = self.target.clone() else {
            return div().into_any_element();
        };
        self.ensure_fields(window, cx);
        let title = match &target {
            EasingTarget::Keyframe {
                property, frame, ..
            } => format!("Easing into the {property} keyframe at frame {frame}"),
            EasingTarget::TransitionBar { .. } => "Easing of the transition bar".to_string(),
        };
        let presets: Vec<AnyElement> = named_types()
            .into_iter()
            .map(|name| {
                let easing = Easing::Type(name.clone());
                let on = self.easing == easing;
                small_button(
                    SharedString::from(format!("ease-preset-{name}")),
                    name,
                    true,
                )
                .when(on, |b| b.bg(theme::selection()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_easing(easing.clone(), cx)))
                .into_any_element()
            })
            .collect();
        let saved: Vec<AnyElement> = self
            .saved
            .iter()
            .enumerate()
            .map(|(index, (name, easing))| {
                let easing = easing.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        small_button(
                            SharedString::from(format!("ease-saved-{index}")),
                            name.clone(),
                            true,
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_easing(easing.clone(), cx)),
                        ),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("ease-saved-del-{index}")),
                            "✕",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if index < this.saved.len() {
                                this.saved.remove(index);
                                let _ = save_library(&this.saved);
                                cx.notify();
                            }
                        })),
                    )
                    .into_any_element()
            })
            .collect();
        let selected_inner = self
            .selected
            .filter(|ix| *ix > 0 && *ix + 1 < self.curve.points.len());
        let field = |field: Option<Entity<TextField>>, width: f32| {
            div()
                .w(px(width))
                .h(px(18.))
                .rounded_sm()
                .bg(theme::field_bg())
                .children(field)
        };
        let progress = self.progress;
        let ball_x = progress.map(|t| self.easing.value_at(t));
        let muted = |text: &str| {
            div()
                .text_color(theme::text_muted())
                .child(text.to_string())
        };
        let heading = |text: &str| {
            div()
                .text_color(theme::text())
                .font_weight(FontWeight::SEMIBOLD)
                .child(text.to_string())
        };

        let dialog = div()
            .id("easing-editor")
            .occlude()
            .w(px(720.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::accent())
            .rounded_md()
            .shadow_lg()
            .text_xs()
            .child(heading(&title))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(self.graph(cx))
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        small_button(
                                            "ease-delete-point",
                                            "Delete point",
                                            selected_inner.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(ix) = selected_inner {
                                                    this.curve.remove_point(ix);
                                                    this.selected = None;
                                                    this.curve_edited(cx);
                                                }
                                            }),
                                        ),
                                    )
                                    .child(
                                        small_button(
                                            "ease-smooth",
                                            "Smooth point",
                                            selected_inner.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(ix) = selected_inner {
                                                    this.curve.unify(ix);
                                                    this.curve_edited(cx);
                                                }
                                            }),
                                        ),
                                    ),
                            )
                            .child(muted("Double-click the curve to add a point.")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .child(heading("Presets"))
                            .child(div().flex().flex_wrap().gap_1().children(presets))
                            .child(heading("Saved curves"))
                            .child(div().flex().flex_wrap().gap_1().children(saved))
                            .when(self.saved.is_empty(), |el| el.child(muted("None yet.")))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(muted("Save as"))
                                    .child(field(self.name.clone(), 120.))
                                    .child(muted("(Enter)")),
                            )
                            .child(heading("As text"))
                            .child(field(self.text.clone(), 380.))
                            .child(muted(
                                "Paste Easing.OutBack or a bezierCurve list, then press Enter.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        small_button(
                            "ease-preview",
                            if self.playing.is_some() {
                                "■ Stop"
                            } else {
                                "▶ Preview"
                            },
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.playing.take().is_some() {
                                this.progress = None;
                                cx.notify();
                            } else {
                                this.preview(cx);
                            }
                        })),
                    )
                    .child(field(self.duration.clone(), 50.))
                    .child(muted("ms"))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(14.))
                            .rounded_sm()
                            .bg(theme::field_bg())
                            .children(ball_x.map(|x| {
                                div()
                                    .absolute()
                                    .top(px(1.))
                                    .left(gpui::relative((x.clamp(-0.1, 1.1) * 0.95) as f32))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(theme::accent())
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(
                        small_button("ease-cancel", "Cancel", true)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                    )
                    .child(
                        small_button("ease-apply", "Apply", true)
                            .bg(theme::accent())
                            .text_color(gpui::white())
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            );

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(dialog)
            .when(self.grab.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_grab_move,
                    Self::on_grab_end,
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_round_trips() {
        let saved = vec![
            (
                "Snappy".to_string(),
                Easing::Bezier(vec![0.2, 0.9, 0.3, 1., 1., 1.]),
            ),
            ("Back".to_string(), Easing::Type("OutBack".into())),
        ];
        assert_eq!(parse_library(&format_library(&saved)), saved);
        assert!(parse_library("no tab here\n\t[1,1]\n").is_empty());
    }
}
