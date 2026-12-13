//! Curves view: the animation curves of the shown timeline's number properties.
//!
//! The list on the left picks the curves shown; 📌 keeps a curve shown and 🔒 protects it
//! from edits. In the graph, frames run left to right and values bottom to top. Drag a
//! keyframe to change its frame and value; the selected keyframe shows the handles of the
//! spline into and out of it. The toolbar sets the interpolation into the selected
//! keyframe (linear, step or spline), smooths its handles, opens the easing editor and
//! deletes it. Double-click a curve to add a keyframe there.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    actions, div, point, prelude::*, px, AnyElement, App, Bounds, Context, CursorStyle, Entity,
    FocusHandle, Hsla, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point, Render,
    SharedString, Subscription, Window,
};
use scene::{same_frame, Easing, ItemId, KeyframeGroup, Op, PropValue, Timeline};

use super::{small_button, track_drag};
use crate::document::{DocEvent, Document};
use crate::easing_editor::{EasingEditor, EasingTarget};
use crate::graph::{capture_bounds, nice_step, polyline, Axis};
use crate::theme;
use crate::timeline_commands as commands;

actions!(curves, [DeleteCurveKeyframe]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("delete", DeleteCurveKeyframe, Some("Curves")),
        KeyBinding::new("backspace", DeleteCurveKeyframe, Some("Curves")),
    ]);
}

const LIST_WIDTH: f32 = 190.;
const COLORS: &[u32] = &[
    0x2d9cdb, 0xf2994a, 0x6fcf97, 0xbb6bd9, 0xeb5757, 0xf2c94c, 0x56ccf2,
];

type TrackKey = (ItemId, String);

#[derive(Clone, Debug, PartialEq)]
struct Selected {
    track: TrackKey,
    frame: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Keyframe,
    /// The handle into the selected keyframe (`true`) or out of it.
    Handle(bool),
}

struct Drag {
    grab: Grab,
    original: Box<Timeline>,
    moved: bool,
}

pub struct CurvesView {
    document: Entity<Document>,
    easing_editor: Entity<EasingEditor>,
    focus_handle: FocusHandle,
    /// Tracks picked in the list. Empty shows every curve.
    picked: HashSet<TrackKey>,
    pinned: HashSet<TrackKey>,
    locked: HashSet<TrackKey>,
    selected: Option<Selected>,
    drag: Option<Drag>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _subscription: Subscription,
}

fn color(index: usize) -> Hsla {
    gpui::rgb(COLORS[index % COLORS.len()]).into()
}

fn number(value: &PropValue) -> Option<f64> {
    value.as_f64()
}

/// Whether every keyframe of the group holds a number, so it can be drawn as a curve.
fn is_numeric(group: &KeyframeGroup) -> bool {
    !group.keyframes.is_empty() && group.keyframes.iter().all(|k| number(&k.value).is_some())
}

/// A segment's single cubic as control points in `0..=1`, if its easing is linear or one
/// bezier segment.
fn segment_handles(easing: &Easing) -> Option<[f64; 4]> {
    match easing {
        Easing::Type(name) if name == "Linear" => Some([1. / 3., 1. / 3., 2. / 3., 2. / 3.]),
        Easing::Bezier(points) if points.len() == 6 => {
            Some([points[0], points[1], points[2], points[3]])
        }
        _ => None,
    }
}

impl CurvesView {
    pub fn new(
        document: Entity<Document>,
        easing_editor: Entity<EasingEditor>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&document, |this, _, _: &DocEvent, cx| {
            this.check_selection(cx);
            cx.notify();
        });
        Self {
            document,
            easing_editor,
            focus_handle: cx.focus_handle(),
            picked: HashSet::new(),
            pinned: HashSet::new(),
            locked: HashSet::new(),
            selected: None,
            drag: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            _subscription: subscription,
        }
    }

    fn timeline(&self, cx: &App) -> Option<Timeline> {
        let doc = self.document.read(cx);
        doc.timeline()
            .and_then(|id| doc.scene().timeline(id))
            .cloned()
    }

    fn check_selection(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = &self.selected else { return };
        let exists = self.timeline(cx).is_some_and(|t| {
            t.group(sel.track.0, &sel.track.1)
                .is_some_and(|g| g.at(sel.frame).is_some())
        });
        if !exists {
            self.selected = None;
        }
    }

    /// The numeric tracks, in timeline order.
    fn tracks(timeline: &Timeline) -> Vec<TrackKey> {
        timeline
            .groups
            .iter()
            .filter(|g| is_numeric(g))
            .map(|g| (g.target, g.property.clone()))
            .collect()
    }

    fn shown(&self, timeline: &Timeline) -> Vec<TrackKey> {
        Self::tracks(timeline)
            .into_iter()
            .filter(|key| {
                self.picked.is_empty() || self.picked.contains(key) || self.pinned.contains(key)
            })
            .collect()
    }

    /// The frame and value axes for the shown curves.
    fn axes(&self, timeline: &Timeline, shown: &[TrackKey]) -> (Axis, Axis) {
        let bounds = self.bounds.get();
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let span = (timeline.end_frame - timeline.start_frame).max(1.);
        for key in shown {
            let Some(group) = timeline.group(key.0, &key.1) else {
                continue;
            };
            // Sample, so overshooting curves fit too.
            for i in 0..=200 {
                let frame = timeline.start_frame + span * f64::from(i) / 200.;
                if let Some(v) = group.value_at(frame).as_ref().and_then(number) {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if !lo.is_finite() {
            (lo, hi) = (0., 1.);
        }
        if (hi - lo).abs() < 1e-9 {
            (lo, hi) = (lo - 1., hi + 1.);
        }
        let pad = (hi - lo) * 0.1;
        (
            Axis {
                min: timeline.start_frame,
                max: timeline.end_frame.max(timeline.start_frame + 1.),
                min_px: 12.,
                max_px: (w - 12.).max(13.),
            },
            Axis {
                min: lo - pad,
                max: hi + pad,
                min_px: (h - 10.).max(11.),
                max_px: 10.,
            },
        )
    }

    fn graph_value(&self, position: Point<Pixels>, axes: (Axis, Axis)) -> (f64, f64) {
        let origin = self.bounds.get().origin;
        (
            axes.0.to_value(f32::from(position.x - origin.x)),
            axes.1.to_value(f32::from(position.y - origin.y)),
        )
    }

    fn edit(&mut self, label: &str, edit: impl FnOnce(&mut Timeline), cx: &mut Context<Self>) {
        let Some(id) = self.document.read(cx).timeline() else {
            return;
        };
        commands::edit_timeline(&self.document, id, label, |t, _| edit(t), cx);
    }

    fn selected_locked(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|s| self.locked.contains(&s.track))
    }

    fn set_interpolation(&mut self, easing: Easing, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        if self.selected_locked() {
            return;
        }
        self.edit(
            "Set interpolation",
            |t| {
                if let Some(k) = t.group_mut(sel.track.0, &sel.track.1).and_then(|g| {
                    g.keyframes
                        .iter_mut()
                        .find(|k| same_frame(k.frame, sel.frame))
                }) {
                    k.easing = easing;
                }
            },
            cx,
        );
    }

    /// Makes the handles into and out of the selected keyframe point in opposite
    /// directions on the graph, so the curve passes through it smoothly.
    fn unify(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(timeline) = self.timeline(cx) else {
            return;
        };
        if self.selected_locked() {
            return;
        }
        let Some(group) = timeline.group(sel.track.0, &sel.track.1) else {
            return;
        };
        let Some(index) = group
            .keyframes
            .iter()
            .position(|k| same_frame(k.frame, sel.frame))
        else {
            return;
        };
        if index == 0 || index + 1 >= group.keyframes.len() {
            return;
        }
        let (a, b, c) = (
            &group.keyframes[index - 1],
            &group.keyframes[index],
            &group.keyframes[index + 1],
        );
        let (Some(va), Some(vb), Some(vc)) = (number(&a.value), number(&b.value), number(&c.value))
        else {
            return;
        };
        let (Some(h_in), Some(h_out)) = (segment_handles(&b.easing), segment_handles(&c.easing))
        else {
            return;
        };
        // Absolute positions (frame, value) of the incoming and outgoing handles.
        let in_abs = (
            a.frame + h_in[2] * (b.frame - a.frame),
            va + h_in[3] * (vb - va),
        );
        let out_abs = (
            b.frame + h_out[0] * (c.frame - b.frame),
            vb + h_out[1] * (vc - vb),
        );
        // Shared slope: the line through both handles.
        let dx = out_abs.0 - in_abs.0;
        let slope = if dx.abs() < 1e-9 {
            0.
        } else {
            (out_abs.1 - in_abs.1) / dx
        };
        let new_in = (in_abs.0, vb - slope * (b.frame - in_abs.0));
        let new_out = (out_abs.0, vb + slope * (out_abs.0 - b.frame));
        let norm = |v: f64, from: f64, to: f64| {
            if (to - from).abs() < 1e-9 {
                0.
            } else {
                (v - from) / (to - from)
            }
        };
        let in_y = norm(new_in.1, va, vb);
        let out_y = norm(new_out.1, vb, vc);
        let flat_in = (vb - va).abs() < 1e-9;
        let flat_out = (vc - vb).abs() < 1e-9;
        self.edit(
            "Unify handles",
            |t| {
                let Some(g) = t.group_mut(sel.track.0, &sel.track.1) else {
                    return;
                };
                if !flat_in {
                    g.keyframes[index].easing =
                        Easing::Bezier(vec![h_in[0], h_in[1], h_in[2], in_y, 1., 1.]);
                }
                if !flat_out {
                    g.keyframes[index + 1].easing =
                        Easing::Bezier(vec![h_out[0], out_y, h_out[2], h_out[3], 1., 1.]);
                }
            },
            cx,
        );
    }

    fn delete_selected(&mut self, _: &DeleteCurveKeyframe, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_locked() {
            return;
        }
        let Some(sel) = self.selected.take() else {
            return;
        };
        self.edit(
            "Delete keyframe",
            |t| {
                t.remove_keyframe(sel.track.0, &sel.track.1, sel.frame);
            },
            cx,
        );
    }

    fn open_easing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(timeline) = self.document.read(cx).timeline() else {
            return;
        };
        self.easing_editor.update(cx, |editor, cx| {
            editor.open(
                EasingTarget::Keyframe {
                    timeline,
                    target: sel.track.0,
                    property: sel.track.1,
                    frame: sel.frame,
                },
                cx,
            )
        });
    }

    // Mouse.

    fn on_graph_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if event.click_count < 2 {
            self.selected = None;
            cx.notify();
            return;
        }
        // Double-click: a keyframe on the nearest shown curve.
        let Some(timeline) = self.timeline(cx) else {
            return;
        };
        let shown = self.shown(&timeline);
        let axes = self.axes(&timeline, &shown);
        let (frame, value) = self.graph_value(event.position, axes);
        let frame = frame
            .round()
            .clamp(timeline.start_frame, timeline.end_frame);
        let nearest = shown
            .iter()
            .filter(|key| !self.locked.contains(*key))
            .filter_map(|key| {
                let v = timeline
                    .group(key.0, &key.1)?
                    .value_at(frame)
                    .as_ref()
                    .and_then(number)?;
                Some((key.clone(), v, (v - value).abs()))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((key, v, _)) = nearest else { return };
        self.edit(
            "Add keyframe",
            |t| t.set_keyframe(key.0, &key.1, frame, PropValue::Number(v)),
            cx,
        );
        self.selected = Some(Selected { track: key, frame });
    }

    fn begin_grab(
        &mut self,
        grab: Grab,
        sel: Selected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        self.selected = Some(sel.clone());
        let Some(original) = self.timeline(cx) else {
            return;
        };
        if self.locked.contains(&sel.track) {
            cx.notify();
            return;
        }
        self.document
            .update(cx, |doc, cx| doc.begin_gesture("Edit curve", cx));
        self.drag = Some(Drag {
            grab,
            original: Box::new(original),
            moved: false,
        });
        cx.notify();
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.selected.clone() else {
            return;
        };
        let Some(drag) = &mut self.drag else { return };
        if !self.document.read(cx).gesture_active() {
            self.drag = None;
            cx.notify();
            return;
        }
        drag.moved = true;
        let original = (*drag.original).clone();
        let grab = drag.grab;
        let shown = self.shown(&original);
        let axes = self.axes(&original, &shown);
        let (frame, value) = self.graph_value(position, axes);
        let mut edited = original.clone();
        let Some(group) = edited.group_mut(sel.track.0, &sel.track.1) else {
            return;
        };
        let Some(index) = group
            .keyframes
            .iter()
            .position(|k| same_frame(k.frame, sel.frame))
        else {
            return;
        };
        let mut new_selected = sel.clone();
        match grab {
            Grab::Keyframe => {
                // Stay between the neighbours, on whole frames.
                let lo = index
                    .checked_sub(1)
                    .map_or(original.start_frame, |i| group.keyframes[i].frame + 1.);
                let hi = group
                    .keyframes
                    .get(index + 1)
                    .map_or(original.end_frame, |k| k.frame - 1.);
                let frame = frame.round().clamp(lo, hi.max(lo));
                let value = (value * 100.).round() / 100.;
                group.keyframes[index].frame = frame;
                group.keyframes[index].value = PropValue::Number(value);
                new_selected.frame = frame;
            }
            Grab::Handle(incoming) => {
                // The segment the handle belongs to: into this keyframe, or into the next.
                let seg = if incoming { index } else { index + 1 };
                if seg == 0 || seg >= group.keyframes.len() {
                    return;
                }
                let (a, b) = (&group.keyframes[seg - 1], &group.keyframes[seg]);
                let (Some(va), Some(vb)) = (number(&a.value), number(&b.value)) else {
                    return;
                };
                let mut h =
                    segment_handles(&b.easing).unwrap_or([1. / 3., 1. / 3., 2. / 3., 2. / 3.]);
                let x = if (b.frame - a.frame).abs() < 1e-9 {
                    0.
                } else {
                    (frame - a.frame) / (b.frame - a.frame)
                };
                let y = if (vb - va).abs() < 1e-9 {
                    None
                } else {
                    Some((value - va) / (vb - va))
                };
                let x = x.clamp(0., 1.);
                if incoming {
                    h[2] = x;
                    if let Some(y) = y {
                        h[3] = y;
                    }
                } else {
                    h[0] = x;
                    if let Some(y) = y {
                        h[1] = y;
                    }
                }
                group.keyframes[seg].easing = Easing::Bezier(vec![h[0], h[1], h[2], h[3], 1., 1.]);
            }
        }
        let _ = self.document.update(cx, |doc, cx| {
            doc.preview(vec![Op::SetTimeline { timeline: edited }], cx)
        });
        self.selected = Some(new_selected);
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
        }
        cx.notify();
    }

    // Rendering.

    fn list(&self, timeline: &Timeline, cx: &mut Context<Self>) -> impl IntoElement {
        let scene = self.document.read(cx).scene();
        let tracks = Self::tracks(timeline);
        let rows: Vec<AnyElement> = tracks
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let name = scene
                    .item(key.0)
                    .map_or("(deleted)".to_string(), |i| i.name.clone());
                let picked = self.picked.contains(key);
                let pinned = self.pinned.contains(key);
                let locked = self.locked.contains(key);
                let id =
                    |what: &str| SharedString::from(format!("curve-{what}-{}-{}", key.0, key.1));
                let k1 = key.clone();
                let k2 = key.clone();
                let k3 = key.clone();
                div()
                    .id(id("row"))
                    .h(theme::ROW_HEIGHT)
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .cursor_pointer()
                    .when(picked, |r| r.bg(theme::selection()))
                    .hover(|s| s.bg(theme::header_bg()))
                    .child(div().size(px(8.)).rounded_sm().bg(color(index)))
                    .child(
                        div()
                            .flex_1()
                            .text_color(theme::text())
                            .child(format!("{name} · {}", key.1)),
                    )
                    .child(
                        div()
                            .id(id("pin"))
                            .text_color(if pinned {
                                theme::text()
                            } else {
                                theme::text_muted()
                            })
                            .child(if pinned { "📌" } else { "pin" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.pinned.remove(&k1) {
                                    this.pinned.insert(k1.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(id("lock"))
                            .text_color(if locked {
                                theme::text()
                            } else {
                                theme::text_muted()
                            })
                            .child(if locked { "🔒" } else { "lock" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.locked.remove(&k2) {
                                    this.locked.insert(k2.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        // Click shows only this curve (plus pinned ones); shift adds.
                        if event.modifiers().shift {
                            if !this.picked.remove(&k3) {
                                this.picked.insert(k3.clone());
                            }
                        } else if this.picked.len() == 1 && this.picked.contains(&k3) {
                            this.picked.clear();
                        } else {
                            this.picked = HashSet::from([k3.clone()]);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("curve-list")
            .w(px(LIST_WIDTH))
            .flex_none()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme::border())
            .children(rows)
            .when(tracks.is_empty(), |el| {
                el.child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("No number properties are animated."),
                )
            })
    }

    fn graph(&self, timeline: &Timeline, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(timeline);
        let axes = self.axes(timeline, &shown);
        let (ax, ay) = axes;
        let to_px = |frame: f64, value: f64| point(px(ax.to_px(frame)), px(ay.to_px(value)));
        let all = Self::tracks(timeline);
        let colors: HashMap<TrackKey, usize> = all
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect();
        let bounds = self.bounds.get();
        let mut layers: Vec<AnyElement> = Vec::new();

        // Grid: frames and values.
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        if w > 0. && h > 0. {
            let fstep = nice_step((ax.max - ax.min) / f64::from((w / 80.).max(1.)));
            let mut f = (ax.min / fstep).ceil() * fstep;
            while f <= ax.max {
                let x = ax.to_px(f);
                layers.push(
                    polyline(
                        vec![point(px(x), px(0.)), point(px(x), px(h))],
                        theme::header_bg(),
                        1.,
                    )
                    .into_any_element(),
                );
                layers.push(
                    div()
                        .absolute()
                        .left(px(x + 2.))
                        .bottom(px(2.))
                        .text_xs()
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(format!("{f}"))
                        .into_any_element(),
                );
                f += fstep;
            }
            let vstep = nice_step((ay.max - ay.min) / f64::from((h / 40.).max(1.)));
            let mut v = (ay.min / vstep).ceil() * vstep;
            while v <= ay.max {
                let y = ay.to_px(v);
                layers.push(
                    polyline(
                        vec![point(px(0.), px(y)), point(px(w), px(y))],
                        theme::header_bg(),
                        1.,
                    )
                    .into_any_element(),
                );
                layers.push(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(y - 12.))
                        .text_xs()
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(scene::PropValue::Number((v * 1000.).round() / 1000.).display())
                        .into_any_element(),
                );
                v += vstep;
            }
            // Playhead.
            let frame = self.document.read(cx).frame();
            let x = ax.to_px(frame);
            layers.push(
                polyline(
                    vec![point(px(x), px(0.)), point(px(x), px(h))],
                    theme::recording(),
                    1.,
                )
                .into_any_element(),
            );
        }

        for key in &shown {
            let Some(group) = timeline.group(key.0, &key.1) else {
                continue;
            };
            let c = color(colors.get(key).copied().unwrap_or(0));
            let span = (timeline.end_frame - timeline.start_frame).max(1.);
            let samples: Vec<Point<Pixels>> = (0..=300)
                .filter_map(|i| {
                    let frame = timeline.start_frame + span * f64::from(i) / 300.;
                    let v = group.value_at(frame).as_ref().and_then(number)?;
                    Some(to_px(frame, v))
                })
                .collect();
            layers.push(polyline(samples, c, 2.).into_any_element());

            for (index, k) in group.keyframes.iter().enumerate() {
                let Some(v) = number(&k.value) else { continue };
                let at = to_px(k.frame, v);
                let sel = Selected {
                    track: key.clone(),
                    frame: k.frame,
                };
                let is_selected = self.selected.as_ref() == Some(&sel);
                if is_selected {
                    // Handles into and out of the keyframe, where the segment is a spline.
                    let handles = [
                        (true, index.checked_sub(1).map(|i| (&group.keyframes[i], k))),
                        (false, group.keyframes.get(index + 1).map(|n| (k, n))),
                    ];
                    for (incoming, segment) in handles {
                        let Some((a, b)) = segment else { continue };
                        let (Some(va), Some(vb)) = (number(&a.value), number(&b.value)) else {
                            continue;
                        };
                        let Some(hd) = segment_handles(&b.easing) else {
                            continue;
                        };
                        let (hx, hy) = if incoming {
                            (hd[2], hd[3])
                        } else {
                            (hd[0], hd[1])
                        };
                        let hp = to_px(a.frame + hx * (b.frame - a.frame), va + hy * (vb - va));
                        layers.push(
                            polyline(vec![at, hp], theme::text_muted(), 1.).into_any_element(),
                        );
                        let sel2 = sel.clone();
                        layers.push(
                            div()
                                .id(SharedString::from(format!("curve-handle-{incoming}")))
                                .absolute()
                                .left(hp.x - px(5.))
                                .top(hp.y - px(5.))
                                .size(px(10.))
                                .rounded_full()
                                .border_1()
                                .border_color(theme::text())
                                .bg(theme::panel_bg())
                                .cursor(CursorStyle::Crosshair)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        this.begin_grab(
                                            Grab::Handle(incoming),
                                            sel2.clone(),
                                            window,
                                            cx,
                                        )
                                    }),
                                )
                                .into_any_element(),
                        );
                    }
                }
                layers.push(
                    div()
                        .id(SharedString::from(format!(
                            "curve-key-{}-{}-{}",
                            key.0, key.1, k.frame
                        )))
                        .absolute()
                        .left(at.x - px(5.))
                        .top(at.y - px(5.))
                        .size(px(10.))
                        .rounded_sm()
                        .border_1()
                        .border_color(theme::border())
                        .bg(if is_selected { gpui::white() } else { c })
                        .cursor(CursorStyle::OpenHand)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.begin_grab(Grab::Keyframe, sel.clone(), window, cx)
                            }),
                        )
                        .into_any_element(),
                );
            }
        }

        div()
            .id("curve-graph")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(theme::field_bg())
            .child(capture_bounds(self.bounds.clone()))
            .children(layers)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_graph_down))
    }

    fn toolbar(&self, timeline: &Timeline, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected.clone();
        let easing = selected.as_ref().and_then(|sel| {
            timeline
                .group(sel.track.0, &sel.track.1)?
                .at(sel.frame)
                .map(|k| k.easing.clone())
        });
        let has = selected.is_some() && !self.selected_locked();
        let first = selected.as_ref().is_some_and(|sel| {
            timeline
                .group(sel.track.0, &sel.track.1)
                .and_then(|g| g.keyframes.first())
                .is_some_and(|k| same_frame(k.frame, sel.frame))
        });
        let kind = match &easing {
            Some(e) if e.is_linear() => "Linear",
            Some(e) if e.is_step() => "Step",
            Some(e) if segment_handles(e).is_some() => "Spline",
            Some(_) => "Custom",
            None => "",
        };
        let mode = |id: &'static str,
                    label: &'static str,
                    easing: Easing,
                    cx: &mut Context<Self>| {
            small_button(id, label, has && !first)
                .when(kind == label, |b| b.bg(theme::selection()))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_interpolation(easing.clone(), cx)),
                )
        };
        let info = match (&selected, &easing) {
            (Some(sel), Some(e)) => {
                let name = self
                    .document
                    .read(cx)
                    .scene()
                    .item(sel.track.0)
                    .map_or(String::new(), |i| i.name.clone());
                let value = timeline
                    .group(sel.track.0, &sel.track.1)
                    .and_then(|g| g.at(sel.frame))
                    .map_or(String::new(), |k| k.value.display());
                format!(
                    "{name} · {} at frame {} = {value} ({})",
                    sel.track.1,
                    sel.frame,
                    e.label()
                )
            }
            _ => "Select a keyframe. Double-click a curve to add one.".into(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .p_1()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child("Into keyframe:"),
            )
            .child(mode("curve-linear", "Linear", Easing::default(), cx))
            .child(mode("curve-step", "Step", Easing::step(), cx))
            .child(mode(
                "curve-spline",
                "Spline",
                Easing::Bezier(scene::SPLINE.to_vec()),
                cx,
            ))
            .child(
                small_button("curve-unify", "Unify handles", has)
                    .on_click(cx.listener(|this, _, _, cx| this.unify(cx))),
            )
            .child(
                small_button("curve-easing", "Easing editor…", has && !first)
                    .on_click(cx.listener(|this, _, window, cx| this.open_easing(window, cx))),
            )
            .child(
                small_button("curve-delete", "Delete", has).on_click(cx.listener(
                    |this, _, window, cx| this.delete_selected(&DeleteCurveKeyframe, window, cx),
                )),
            )
            .child(div().flex_1())
            .child(div().text_color(theme::text_muted()).child(info))
    }
}

impl Render for CurvesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .key_context("Curves")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::delete_selected))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.drag.is_some() {
                        this.on_drag_end(window, cx)
                    }
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg());
        let Some(timeline) = self.timeline(cx) else {
            return root.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("No timeline. Add one in the Timeline view to edit its curves."),
            );
        };
        root.child(self.toolbar(&timeline, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.list(&timeline, cx))
                    .child(self.graph(&timeline, cx)),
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
    fn handles_of_linear_and_spline_segments() {
        assert_eq!(
            segment_handles(&Easing::default()),
            Some([1. / 3., 1. / 3., 2. / 3., 2. / 3.])
        );
        assert_eq!(
            segment_handles(&Easing::Bezier(vec![0.1, 0.2, 0.3, 0.4, 1., 1.])),
            Some([0.1, 0.2, 0.3, 0.4])
        );
        assert_eq!(segment_handles(&Easing::step()), None);
        assert_eq!(segment_handles(&Easing::Type("OutBack".into())), None);
    }
}
