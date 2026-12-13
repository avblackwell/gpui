//! Timeline view: keyframe animation of properties.
//!
//! The toolbar picks the timeline, moves the playhead (to start, previous and next
//! keyframe, to end, a frame field, Space to play) and turns on record mode. The tracks
//! show one row per animated property, grouped by item: drag a keyframe to move it, click
//! it to edit its value, frame and easing below, Delete removes it. Settings edit the
//! timeline's frames, its animations and what each state does with it.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    actions, canvas, div, prelude::*, px, AnyElement, App, Context, CursorStyle, Entity,
    FocusHandle, FontWeight, Hsla, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels,
    Point, Render, SharedString, Subscription, Task, Window,
};
use scene::{
    named_types, Easing, ItemId, Keyframe, Op, StateId, StateTimeline, Timeline as Model,
    TimelineAnimation, TimelineId,
};

use super::{small_button, track_drag};
use crate::document::{DocEvent, Document};
use crate::easing_editor::{EasingEditor, EasingTarget};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;
use crate::timeline_commands as commands;

actions!(
    timeline,
    [
        /// Play the timeline from the playhead, or stop it.
        TogglePlayback,
        /// Delete the selected keyframe.
        DeleteKeyframe,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("space", TogglePlayback, Some("Timeline")),
        KeyBinding::new("delete", DeleteKeyframe, Some("Timeline")),
        KeyBinding::new("backspace", DeleteKeyframe, Some("Timeline")),
    ]);
}

const LABEL_WIDTH: f32 = 210.;
/// Room left of the first frame so its keyframes are not cut off.
const PAD: f32 = 8.;
const ZOOM_STEPS: &[f32] = &[0.05, 0.1, 0.2, 0.3, 0.4, 0.6, 0.8, 1.2, 2., 4.];
const DEFAULT_ZOOM: usize = 4;
const TRACK_COLORS: &[u32] = &[0x2d9cdb, 0xf2994a, 0x6fcf97, 0xbb6bd9, 0xeb5757, 0xf2c94c];
/// Pixels the pointer must travel before a press on a keyframe becomes a drag.
const DRAG_THRESHOLD: f32 = 3.;

/// A keyframe, by where it is.
#[derive(Clone, Debug, PartialEq)]
struct KeyRef {
    target: ItemId,
    property: String,
    frame: f64,
}

enum Drag {
    Playhead,
    Keyframe {
        key: KeyRef,
        start_x: Pixels,
        original: Box<Model>,
        moved: bool,
    },
}

pub struct Timeline {
    document: Entity<Document>,
    easing_editor: Entity<EasingEditor>,
    focus_handle: FocusHandle,
    zoom: usize,
    selected: Option<KeyRef>,
    drag: Option<Drag>,
    /// Window x of the tracks' frame axis, captured during prepaint.
    lane_origin: Rc<Cell<Pixels>>,
    fields: HashMap<String, (Entity<TextField>, Subscription)>,
    show_settings: bool,
    clipboard: Vec<(String, Vec<Keyframe>)>,
    track_colors: HashMap<(ItemId, String), usize>,
    playing: Option<Task<()>>,
    _subscription: Subscription,
}

fn color(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}

fn fmt(n: f64) -> String {
    scene::PropValue::Number(n).display()
}

impl Timeline {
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
            zoom: DEFAULT_ZOOM,
            selected: None,
            drag: None,
            lane_origin: Rc::new(Cell::new(px(0.))),
            fields: HashMap::new(),
            show_settings: false,
            clipboard: Vec::new(),
            track_colors: HashMap::new(),
            playing: None,
            _subscription: subscription,
        }
    }

    fn scale(&self) -> f32 {
        ZOOM_STEPS[self.zoom]
    }

    fn current(&self, cx: &App) -> Option<Model> {
        let doc = self.document.read(cx);
        doc.timeline()
            .and_then(|id| doc.scene().timeline(id))
            .cloned()
    }

    /// Drops the keyframe selection when the keyframe is gone, as after undo.
    fn check_selection(&mut self, cx: &mut Context<Self>) {
        let Some(key) = &self.selected else { return };
        let exists = self.current(cx).is_some_and(|t| {
            t.group(key.target, &key.property)
                .is_some_and(|g| g.at(key.frame).is_some())
        });
        if !exists {
            self.selected = None;
        }
    }

    fn edit(&mut self, label: &str, edit: impl FnOnce(&mut Model), cx: &mut Context<Self>) {
        let Some(id) = self.document.read(cx).timeline() else {
            return;
        };
        commands::edit_timeline(&self.document, id, label, |t, _| edit(t), cx);
    }

    fn x_of(&self, frame: f64, start: f64) -> f32 {
        ((frame - start) as f32) * self.scale() + PAD
    }

    fn frame_at(&self, x: Pixels, timeline: &Model) -> f64 {
        let local = f32::from(x - self.lane_origin.get()) - PAD;
        let frame = timeline.start_frame + f64::from(local / self.scale());
        frame.round().clamp(
            timeline.start_frame,
            timeline.end_frame.max(timeline.start_frame),
        )
    }

    // Text fields, created on demand and keyed by what they edit.

    fn field(
        &mut self,
        key: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some((field, _)) = self.fields.get(key) {
            let field = field.clone();
            field.update(cx, |field, cx| {
                if !field.is_dirty() && field.text() != text {
                    field.set_text(text, cx);
                }
            });
            return field;
        }
        let field = cx.new(|cx| TextField::new(text, window, cx));
        let owned = key.to_string();
        let subscription = cx.subscribe(&field, move |this, field, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            this.commit(&owned, text.trim(), cx);
            // Show the value as stored, or the old one if the text did not parse.
            field.update(cx, |f, cx| f.set_text(f.text().to_string(), cx));
            this.fields.remove(&owned);
            cx.notify();
        });
        self.fields
            .insert(key.to_string(), (field.clone(), subscription));
        field
    }

    /// Commits typed but not entered values, such as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let drafts: Vec<(String, String)> = self
            .fields
            .iter()
            .filter(|(_, (field, _))| field.read(cx).is_dirty())
            .map(|(key, (field, _))| (key.clone(), field.read(cx).text().to_string()))
            .collect();
        for (key, text) in drafts {
            self.commit(&key, text.trim(), cx);
            self.fields.remove(&key);
        }
    }

    fn report(&self, message: String, cx: &mut Context<Self>) {
        self.document
            .update(cx, |doc, cx| doc.report_error(message, cx));
    }

    fn commit(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let number = text.parse::<f64>().ok().filter(|n| n.is_finite());
        let parts: Vec<&str> = key.split(':').collect();
        match parts.as_slice() {
            ["frame"] => match number {
                Some(n) => self.document.update(cx, |doc, cx| doc.set_frame(n, cx)),
                None => self.report(format!("\"{text}\" is not a frame"), cx),
            },
            ["start"] | ["end"] => {
                let Some(n) = number else {
                    return self.report(format!("\"{text}\" is not a frame"), cx);
                };
                let is_start = parts[0] == "start";
                self.edit(
                    "Set timeline frames",
                    |t| {
                        if is_start {
                            t.start_frame = n.min(t.end_frame);
                        } else {
                            t.end_frame = n.max(t.start_frame);
                        }
                    },
                    cx,
                );
            }
            ["binding"] => {
                let binding = (!text.is_empty()).then(|| scene::Expr::new(text));
                self.edit("Bind current frame", |t| t.frame_binding = binding, cx);
            }
            ["anim", index, what] => {
                let Ok(index) = index.parse::<usize>() else {
                    return;
                };
                let what = what.to_string();
                let parsed: Option<AnimationEdit> = match what.as_str() {
                    "from" => {
                        number.map(|n| Box::new(move |a: &mut TimelineAnimation| a.from = n) as _)
                    }
                    "to" => {
                        number.map(|n| Box::new(move |a: &mut TimelineAnimation| a.to = n) as _)
                    }
                    "duration" => text
                        .trim_end_matches("ms")
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .map(|n| Box::new(move |a: &mut TimelineAnimation| a.duration = n) as _),
                    "loops" => {
                        let loops = match text {
                            "infinite" | "∞" | "-1" => Some(-1),
                            other => other.parse::<i32>().ok().filter(|n| *n >= 1),
                        };
                        loops.map(|n| Box::new(move |a: &mut TimelineAnimation| a.loops = n) as _)
                    }
                    "name" => {
                        let name = text.to_string();
                        Some(Box::new(move |a: &mut TimelineAnimation| a.name = name) as _)
                    }
                    _ => None,
                };
                match parsed {
                    Some(apply) => {
                        let old_name = self
                            .current(cx)
                            .and_then(|t| t.animations.get(index).map(|a| a.name.clone()));
                        self.edit(
                            "Edit timeline animation",
                            |t| {
                                if let Some(a) = t.animations.get_mut(index) {
                                    apply(a);
                                    // States that run it follow a rename.
                                    let new_name = a.name.clone();
                                    if let Some(old) = old_name {
                                        for (_, binding) in &mut t.states {
                                            if *binding == StateTimeline::Animation(old.clone()) {
                                                *binding =
                                                    StateTimeline::Animation(new_name.clone());
                                            }
                                        }
                                    }
                                }
                            },
                            cx,
                        );
                    }
                    None => self.report(format!("\"{text}\" is not a valid {what}"), cx),
                }
            }
            ["state", state, "frame"] => {
                let state = self.state_by_key(state, cx);
                match (state, number) {
                    (Some(state), Some(n)) => self.edit(
                        "Bind timeline to state",
                        |t| set_state_binding(t, state, Some(StateTimeline::Frame(n))),
                        cx,
                    ),
                    _ => self.report(format!("\"{text}\" is not a frame"), cx),
                }
            }
            ["key", "value"] => self.commit_key_value(text, cx),
            ["key", "frame"] => match number {
                Some(n) => self.move_selected(n.round(), cx),
                None => self.report(format!("\"{text}\" is not a frame"), cx),
            },
            _ => {}
        }
    }

    fn state_by_key(&self, key: &str, cx: &App) -> Option<StateId> {
        self.document
            .read(cx)
            .scene()
            .states()
            .iter()
            .find(|s| s.id.to_string() == key)
            .map(|s| s.id)
    }

    fn commit_key_value(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let kind = self
            .document
            .read(cx)
            .scene()
            .type_info(key.target)
            .and_then(|info| info.prop(&key.property))
            .map(|spec| spec.kind);
        let Some(value) = kind.and_then(|kind| kind.parse(text)) else {
            return self.report(
                format!("\"{text}\" is not a valid value for {}", key.property),
                cx,
            );
        };
        self.edit(
            "Set keyframe value",
            |t| {
                if let Some(g) = t.group_mut(key.target, &key.property) {
                    g.set(key.frame, value);
                }
            },
            cx,
        );
    }

    /// Moves the selected keyframe to `frame`, unless another keyframe of its track is
    /// there.
    fn move_selected(&mut self, frame: f64, cx: &mut Context<Self>) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let Some(timeline) = self.current(cx) else {
            return;
        };
        let mut moved = timeline.clone();
        if !move_keyframe(&mut moved, &key, frame) {
            return;
        }
        self.edit("Move keyframe", |t| *t = moved, cx);
        self.selected = Some(KeyRef { frame, ..key });
    }

    fn delete_selected(&mut self, _: &DeleteKeyframe, _: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected.take() else {
            return;
        };
        self.edit(
            "Delete keyframe",
            |t| {
                t.remove_keyframe(key.target, &key.property, key.frame);
            },
            cx,
        );
    }

    // Playback.

    fn toggle_playback(&mut self, _: &TogglePlayback, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play(None, cx);
    }

    /// Plays animation `index` of the timeline (the first one if `None`), or the whole
    /// timeline over a second per thousand frames if it has none. Playing again stops.
    fn toggle_play(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.playing.take().is_some() {
            cx.notify();
            return;
        }
        let Some(timeline) = self.current(cx) else {
            return;
        };
        let animation = timeline
            .animations
            .get(index.unwrap_or(0))
            .cloned()
            .unwrap_or_else(|| {
                let mut a = TimelineAnimation::new("", timeline.start_frame, timeline.end_frame);
                a.duration = (timeline.end_frame - timeline.start_frame).abs().max(1.) as u32;
                a
            });
        // Start from the playhead when it is inside the animation's range.
        let frame = self.document.read(cx).frame();
        let (lo, hi) = (
            animation.from.min(animation.to),
            animation.from.max(animation.to),
        );
        let span = animation.to - animation.from;
        let offset_ms = if frame > lo && frame < hi && span != 0. {
            (frame - animation.from) / span * f64::from(animation.duration)
        } else {
            0.
        };
        let start = Instant::now();
        let document = self.document.clone();
        self.playing = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let ms = start.elapsed().as_secs_f64() * 1000. + offset_ms;
            let (frame, finished) = animation.frame_at(ms);
            document.update(cx, |doc, cx| doc.set_frame(frame.round(), cx));
            if finished {
                this.update(cx, |this, cx| {
                    this.playing = None;
                    cx.notify();
                })
                .ok();
                break;
            }
        }));
        cx.notify();
    }

    fn jump(&mut self, to: Jump, cx: &mut Context<Self>) {
        let Some(timeline) = self.current(cx) else {
            return;
        };
        let frame = self.document.read(cx).frame();
        let frames = commands::keyframe_frames(&timeline);
        let target = match to {
            Jump::Start => Some(timeline.start_frame),
            Jump::End => Some(timeline.end_frame),
            Jump::Previous => frames.iter().rev().find(|f| **f < frame - 1e-6).copied(),
            Jump::Next => frames.iter().find(|f| **f > frame + 1e-6).copied(),
        };
        if let Some(target) = target {
            self.document
                .update(cx, |doc, cx| doc.set_frame(target, cx));
        }
    }

    // Dragging the playhead and keyframes.

    fn begin_playhead(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(timeline) = self.current(cx) else {
            return;
        };
        let frame = self.frame_at(event.position.x, &timeline);
        self.document.update(cx, |doc, cx| doc.set_frame(frame, cx));
        self.drag = Some(Drag::Playhead);
        cx.notify();
    }

    fn begin_keyframe(
        &mut self,
        key: KeyRef,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        let Some(original) = self.current(cx) else {
            return;
        };
        self.selected = Some(key.clone());
        self.document
            .update(cx, |doc, cx| doc.begin_gesture("Move keyframe", cx));
        self.drag = Some(Drag::Keyframe {
            key,
            start_x: event.position.x,
            original: Box::new(original),
            moved: false,
        });
        cx.notify();
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(timeline) = self.current(cx) else {
            return;
        };
        let scale = self.scale();
        match &mut self.drag {
            Some(Drag::Playhead) => {
                let frame = self.frame_at(position.x, &timeline);
                self.document.update(cx, |doc, cx| doc.set_frame(frame, cx));
            }
            Some(Drag::Keyframe {
                key,
                start_x,
                original,
                moved,
            }) => {
                if !self.document.read(cx).gesture_active() {
                    self.drag = None;
                    cx.notify();
                    return;
                }
                let dx = f32::from(position.x - *start_x);
                if !*moved && dx.abs() < DRAG_THRESHOLD {
                    return;
                }
                *moved = true;
                let frame = (key.frame + f64::from(dx / scale))
                    .round()
                    .clamp(original.start_frame, original.end_frame);
                let mut edited = (**original).clone();
                if move_keyframe(&mut edited, key, frame) {
                    let _ = self.document.update(cx, |doc, cx| {
                        doc.preview(vec![Op::SetTimeline { timeline: edited }], cx)
                    });
                    self.selected = Some(KeyRef {
                        frame,
                        ..key.clone()
                    });
                }
            }
            None => {}
        }
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Drag::Keyframe { .. }) = self.drag.take() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
        }
        cx.notify();
    }

    // Rendering.

    fn toolbar(
        &mut self,
        timeline: Option<&Model>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let doc = self.document.read(cx);
        let shown = doc.timeline();
        let recording = doc.recording();
        let frame = doc.frame();
        let chips: Vec<(TimelineId, String)> = doc
            .scene()
            .timelines()
            .iter()
            .map(|t| (t.id, t.name.clone()))
            .collect();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .p_1()
            .border_b_1()
            .border_color(theme::border())
            .text_xs();
        for (id, name) in chips {
            bar = bar.child(
                small_button(SharedString::from(format!("timeline-{id}")), name, true)
                    .when(shown == Some(id), |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = None;
                        this.fields.clear();
                        this.document
                            .update(cx, |doc, cx| doc.set_timeline(Some(id), cx));
                    })),
            );
        }
        bar = bar.child(
            small_button("timeline-add", "+ Timeline", true).on_click(cx.listener(
                |this, _, _, cx| {
                    this.fields.clear();
                    commands::add_timeline(&this.document, cx);
                },
            )),
        );
        let Some(timeline) = timeline else {
            return bar;
        };
        let id = timeline.id;
        let settings = self.show_settings;
        let playing = self.playing.is_some();
        let frame_field = self.field("frame", fmt(frame), window, cx);
        let jump = |key: &'static str, label: &'static str, to: Jump, cx: &mut Context<Self>| {
            small_button(key, label, true)
                .on_click(cx.listener(move |this, _, _, cx| this.jump(to, cx)))
        };
        bar.child(
            small_button("timeline-settings", "Settings", true)
                .when(settings, |b| b.bg(theme::selection()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_settings = !this.show_settings;
                    cx.notify();
                })),
        )
        .child(
            small_button("timeline-delete", "Delete", true).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.playing = None;
                    this.fields.clear();
                    commands::remove_timeline(&this.document, id, cx);
                },
            )),
        )
        .child(div().w(px(10.)))
        .child(jump("to-start", "⏮", Jump::Start, cx))
        .child(jump("prev-key", "◆◀", Jump::Previous, cx))
        .child(
            small_button("play", if playing { "⏸" } else { "▶" }, true)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_play(None, cx))),
        )
        .child(jump("next-key", "▶◆", Jump::Next, cx))
        .child(jump("to-end", "⏭", Jump::End, cx))
        .child(field_box(frame_field, 50.))
        .child(
            div()
                .text_color(theme::text_muted())
                .child(format!("/ {}", fmt(timeline.end_frame))),
        )
        .child(
            small_button("record", "● Rec", true)
                .when(recording, |b| {
                    b.bg(theme::recording()).text_color(gpui::white())
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.document
                        .update(cx, |doc, cx| doc.set_recording(!recording, cx));
                })),
        )
        .when(!timeline.enabled, |bar| {
            bar.child(
                div()
                    .text_color(theme::text_muted())
                    .child("(disabled: not applied on the canvas)"),
            )
        })
        .child(div().flex_1())
        .child(
            small_button("timeline-zoom-out", "−", self.zoom > 0).on_click(cx.listener(
                |this, _, _, cx| {
                    this.zoom = this.zoom.saturating_sub(1);
                    cx.notify();
                },
            )),
        )
        .child(
            div()
                .id("timeline-zoom")
                .w(px(60.))
                .h(px(6.))
                .rounded_sm()
                .bg(theme::field_bg())
                .child(
                    div()
                        .h_full()
                        .rounded_sm()
                        .bg(theme::accent())
                        .w(px(60. * (self.zoom + 1) as f32 / ZOOM_STEPS.len() as f32)),
                ),
        )
        .child(
            small_button("timeline-zoom-in", "+", self.zoom + 1 < ZOOM_STEPS.len()).on_click(
                cx.listener(|this, _, _, cx| {
                    this.zoom = (this.zoom + 1).min(ZOOM_STEPS.len() - 1);
                    cx.notify();
                }),
            ),
        )
    }

    fn tick_step(&self) -> u32 {
        let target = 60. / self.scale();
        [5, 10, 25, 50, 100, 250, 500, 1000, 2500]
            .into_iter()
            .find(|step| *step as f32 >= target)
            .unwrap_or(5000)
    }

    fn tracks(&mut self, timeline: &Model, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let frame = doc.frame();
        let start = timeline.start_frame;
        let lane_width = self.x_of(timeline.end_frame, start) + PAD + 40.;
        let playhead_x = self.x_of(frame, start);

        // Items in tree order, each with its animated properties.
        let order: HashMap<ItemId, usize> = scene
            .flatten()
            .into_iter()
            .enumerate()
            .map(|(i, (id, _))| (id, i))
            .collect();
        let mut targets: Vec<ItemId> = timeline.targets().collect();
        targets.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
        targets.dedup();
        let names: HashMap<ItemId, String> = targets
            .iter()
            .map(|id| {
                (
                    *id,
                    scene
                        .item(*id)
                        .map_or("(deleted)".to_string(), |item| item.name.clone()),
                )
            })
            .collect();

        let origin = self.lane_origin.clone();
        let step = self.tick_step();
        let ticks: Vec<AnyElement> = {
            let first = (start / step as f64).ceil() as i64 * step as i64;
            let mut out = Vec::new();
            let mut f = first;
            while (f as f64) <= timeline.end_frame {
                out.push(
                    div()
                        .absolute()
                        .left(px(self.x_of(f as f64, start)))
                        .top(px(3.))
                        .pl_1()
                        .border_l_1()
                        .border_color(theme::text_muted())
                        .whitespace_nowrap()
                        .child(f.to_string())
                        .into_any_element(),
                );
                f += step as i64;
            }
            out
        };
        let playhead_line = || {
            div()
                .absolute()
                .left(px(playhead_x))
                .top_0()
                .bottom_0()
                .w(px(1.))
                .bg(theme::recording())
        };
        let ruler = div()
            .flex()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(div().w(px(LABEL_WIDTH)).flex_none())
            .child(
                div()
                    .id("timeline-ruler")
                    .relative()
                    .flex_none()
                    .w(px(lane_width))
                    .h_full()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .cursor(CursorStyle::ResizeLeftRight)
                    .child(
                        canvas(
                            move |bounds, _, _| origin.set(bounds.origin.x),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(ticks)
                    .child(
                        div()
                            .absolute()
                            .left(px(playhead_x - 4.))
                            .top_0()
                            .w(px(9.))
                            .h(px(8.))
                            .rounded_sm()
                            .bg(theme::recording()),
                    )
                    .child(playhead_line())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.begin_playhead(event, window, cx)
                        }),
                    ),
            );

        let mut rows: Vec<AnyElement> = Vec::new();
        for target in targets {
            let name = names[&target].clone();
            let groups: Vec<_> = timeline
                .groups
                .iter()
                .filter(|g| g.target == target)
                .collect();
            let summary: Vec<f64> = {
                let mut frames: Vec<f64> = groups
                    .iter()
                    .flat_map(|g| g.keyframes.iter().map(|k| k.frame))
                    .collect();
                frames.sort_by(f64::total_cmp);
                frames.dedup();
                frames
            };
            let has_clipboard = !self.clipboard.is_empty();
            let key = |what: &str| SharedString::from(format!("tl-{what}-{target}"));
            rows.push(
                div()
                    .flex()
                    .h(theme::ROW_HEIGHT)
                    .bg(theme::header_bg())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .w(px(LABEL_WIDTH))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(div().flex_1().child(name))
                            .child(
                                small_button(key("copy"), "Copy", true).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(t) = this.current(cx) {
                                            this.clipboard = commands::copy_keyframes(&t, target);
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .child(small_button(key("paste"), "Paste", has_clipboard).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    let Some(id) = this.document.read(cx).timeline() else {
                                        return;
                                    };
                                    let copied = this.clipboard.clone();
                                    commands::paste_keyframes(
                                        &this.document,
                                        id,
                                        target,
                                        &copied,
                                        cx,
                                    );
                                }),
                            ))
                            .child(small_button(key("delete"), "✕", true).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let Some(id) = this.document.read(cx).timeline() else {
                                        return;
                                    };
                                    commands::delete_keyframes(
                                        &this.document,
                                        id,
                                        target,
                                        None,
                                        cx,
                                    );
                                },
                            ))),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(lane_width))
                            .children(summary.into_iter().map(|f| {
                                div()
                                    .absolute()
                                    .left(px(self.x_of(f, start) - 4.))
                                    .top(px(3.))
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("◆")
                            }))
                            .child(playhead_line()),
                    )
                    .into_any_element(),
            );
            for group in groups {
                let prop = group.property.clone();
                let color_index = self
                    .track_colors
                    .get(&(target, prop.clone()))
                    .copied()
                    .unwrap_or(0);
                let track_color = color(TRACK_COLORS[color_index % TRACK_COLORS.len()]);
                let rkey = |what: &str| SharedString::from(format!("tl-{what}-{target}-{prop}"));
                let diamonds: Vec<AnyElement> = group
                    .keyframes
                    .iter()
                    .map(|k| {
                        let key_ref = KeyRef {
                            target,
                            property: prop.clone(),
                            frame: k.frame,
                        };
                        let selected = self.selected.as_ref() == Some(&key_ref);
                        div()
                            .id(SharedString::from(format!(
                                "tl-key-{target}-{prop}-{}",
                                k.frame
                            )))
                            .absolute()
                            .left(px(self.x_of(k.frame, start) - 5.))
                            .top(px(1.))
                            .text_sm()
                            .cursor(CursorStyle::OpenHand)
                            .text_color(if selected { gpui::white() } else { track_color })
                            .child("◆")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.begin_keyframe(key_ref.clone(), event, window, cx)
                                }),
                            )
                            .into_any_element()
                    })
                    .collect();
                // Lines between keyframes, as in Qt Design Studio.
                let spans: Vec<AnyElement> = group
                    .keyframes
                    .windows(2)
                    .map(|pair| {
                        let a = self.x_of(pair[0].frame, start);
                        let b = self.x_of(pair[1].frame, start);
                        div()
                            .absolute()
                            .left(px(a))
                            .w(px((b - a).max(0.)))
                            .top(px(10.))
                            .h(px(2.))
                            .bg(track_color.opacity(0.5))
                            .into_any_element()
                    })
                    .collect();
                let prop_for_delete = prop.clone();
                let prop_for_color = prop.clone();
                rows.push(
                    div()
                        .flex()
                        .h(theme::ROW_HEIGHT)
                        .border_b_1()
                        .border_color(theme::header_bg())
                        .child(
                            div()
                                .w(px(LABEL_WIDTH))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .pl_4()
                                .pr_2()
                                .text_xs()
                                .text_color(theme::text())
                                .child(
                                    div()
                                        .id(rkey("color"))
                                        .size(px(10.))
                                        .rounded_sm()
                                        .bg(track_color)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let entry = this
                                                .track_colors
                                                .entry((target, prop_for_color.clone()))
                                                .or_insert(0);
                                            *entry = (*entry + 1) % TRACK_COLORS.len();
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1().child(prop.clone()))
                                .child(
                                    div()
                                        .id(rkey("remove"))
                                        .text_color(theme::text_muted())
                                        .hover(|s| s.text_color(theme::text()))
                                        .cursor_pointer()
                                        .child("✕")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let Some(id) = this.document.read(cx).timeline() else {
                                                return;
                                            };
                                            commands::delete_keyframes(
                                                &this.document,
                                                id,
                                                target,
                                                Some(&prop_for_delete),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .w(px(lane_width))
                                .children(spans)
                                .child(playhead_line())
                                .children(diamonds),
                        )
                        .into_any_element(),
                );
            }
        }
        let empty = timeline.groups.is_empty();
        div()
            .id("timeline-tracks")
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .child(ruler)
            .children(rows)
            .when(empty, |el| {
                el.child(div().p_2().text_xs().text_color(theme::text_muted()).child(
                    "No keyframes yet. Turn on ● Rec and change properties at the \
                             playhead, or use ◆ next to a property in Properties.",
                ))
            })
    }

    fn keyframe_details(
        &mut self,
        timeline: &Model,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.selected.clone()?;
        let keyframe = timeline
            .group(key.target, &key.property)?
            .at(key.frame)?
            .clone();
        let doc = self.document.read(cx);
        let name = doc
            .scene()
            .item(key.target)
            .map_or("(deleted)".to_string(), |i| i.name.clone());
        let value_field = self.field("key:value", keyframe.value.display(), window, cx);
        let frame_field = self.field("key:frame", fmt(keyframe.frame), window, cx);
        let presets = named_types();
        let position = presets
            .iter()
            .position(|n| keyframe.easing == Easing::Type(n.clone()));
        let step = |delta: isize| {
            let next = match position {
                Some(ix) => (ix as isize + delta).rem_euclid(presets.len() as isize) as usize,
                None => 0,
            };
            Easing::Type(presets[next].clone())
        };
        let easing_button = |id: &'static str,
                             label: &'static str,
                             easing: Easing,
                             key: KeyRef,
                             cx: &mut Context<Self>| {
            small_button(id, label, true).on_click(cx.listener(move |this, _, _, cx| {
                let easing = easing.clone();
                let key = key.clone();
                this.edit(
                    "Set keyframe easing",
                    move |t| {
                        if let Some(g) = t.group_mut(key.target, &key.property) {
                            if let Some(k) = g
                                .keyframes
                                .iter_mut()
                                .find(|k| scene::same_frame(k.frame, key.frame))
                            {
                                k.easing = easing;
                            }
                        }
                    },
                    cx,
                );
            }))
        };
        let muted = |text: String| div().text_color(theme::text_muted()).child(text);
        let editor_key = key.clone();
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .p_1()
                .border_t_1()
                .border_color(theme::border())
                .text_xs()
                .child(muted(format!("{name} · {}   Value", key.property)))
                .child(field_box(value_field, 90.))
                .child(muted("Frame".into()))
                .child(field_box(frame_field, 50.))
                .child(muted("Easing in".into()))
                .child(easing_button(
                    "key-ease-prev",
                    "◀",
                    step(-1),
                    key.clone(),
                    cx,
                ))
                .child(
                    div()
                        .min_w(px(84.))
                        .px_1()
                        .text_color(theme::text())
                        .child(keyframe.easing.label()),
                )
                .child(easing_button(
                    "key-ease-next",
                    "▶",
                    step(1),
                    key.clone(),
                    cx,
                ))
                .child(
                    small_button("key-curve", "Edit curve…", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let Some(timeline) = this.document.read(cx).timeline() else {
                                return;
                            };
                            let key = editor_key.clone();
                            this.easing_editor.update(cx, |editor, cx| {
                                editor.open(
                                    EasingTarget::Keyframe {
                                        timeline,
                                        target: key.target,
                                        property: key.property,
                                        frame: key.frame,
                                    },
                                    cx,
                                )
                            });
                        },
                    )),
                )
                .child(
                    small_button("key-delete", "Delete", true).on_click(cx.listener(
                        |this, _, window, cx| this.delete_selected(&DeleteKeyframe, window, cx),
                    )),
                )
                .into_any_element(),
        )
    }

    fn settings(
        &mut self,
        timeline: &Model,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let start = self.field("start", fmt(timeline.start_frame), window, cx);
        let end = self.field("end", fmt(timeline.end_frame), window, cx);
        let binding_text = timeline
            .frame_binding
            .as_ref()
            .map_or(String::new(), |e| e.source.clone());
        let binding = self.field("binding", binding_text, window, cx);
        binding.update(cx, |f, _| f.set_placeholder("bind to, e.g. slider.value"));
        let enabled = timeline.enabled;
        let muted = |text: &str| {
            div()
                .text_color(theme::text_muted())
                .child(text.to_string())
        };
        let heading = |text: &str| {
            div()
                .mt_1()
                .text_color(theme::text())
                .font_weight(FontWeight::SEMIBOLD)
                .child(text.to_string())
        };
        let states: Vec<(StateId, String)> = self
            .document
            .read(cx)
            .scene()
            // Timelines are bound to the root's own states.
            .states_in(None)
            .map(|s| (s.id, s.name.clone()))
            .collect();

        let mut animation_rows: Vec<AnyElement> = Vec::new();
        for (index, animation) in timeline.animations.iter().enumerate() {
            let f = |this: &mut Self,
                     what: &str,
                     text: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
                this.field(&format!("anim:{index}:{what}"), text, window, cx)
            };
            let name = f(self, "name", animation.name.clone(), window, cx);
            let from = f(self, "from", fmt(animation.from), window, cx);
            let to = f(self, "to", fmt(animation.to), window, cx);
            let duration = f(self, "duration", animation.duration.to_string(), window, cx);
            let loops_text = if animation.loops < 0 {
                "infinite".to_string()
            } else {
                animation.loops.to_string()
            };
            let loops = f(self, "loops", loops_text, window, cx);
            let toggle = |id: String,
                          label: &str,
                          on: bool,
                          apply: fn(&mut TimelineAnimation, bool),
                          cx: &mut Context<Self>| {
                small_button(
                    SharedString::from(id),
                    format!("{} {label}", if on { "☑" } else { "☐" }),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(
                        "Edit timeline animation",
                        |t| {
                            if let Some(a) = t.animations.get_mut(index) {
                                apply(a, !on);
                            }
                        },
                        cx,
                    )
                }))
            };
            // On finish: none, then each state in turn.
            let finished = animation
                .finished_state
                .and_then(|s| states.iter().position(|(id, _)| *id == s));
            let next_finished = match finished {
                None => states.first().map(|(id, _)| *id),
                Some(ix) => states.get(ix + 1).map(|(id, _)| *id),
            };
            let finished_label = finished.map_or("none".to_string(), |ix| states[ix].1.clone());
            animation_rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .child(field_box(name, 110.))
                    .child(muted("From"))
                    .child(field_box(from, 44.))
                    .child(muted("To"))
                    .child(field_box(to, 44.))
                    .child(muted("Duration"))
                    .child(field_box(duration, 50.))
                    .child(muted("ms  Loops"))
                    .child(field_box(loops, 50.))
                    .child(toggle(
                        format!("anim-pp-{index}"),
                        "Ping-pong",
                        animation.ping_pong,
                        |a, v| a.ping_pong = v,
                        cx,
                    ))
                    .child(toggle(
                        format!("anim-run-{index}"),
                        "Run at start",
                        animation.running,
                        |a, v| a.running = v,
                        cx,
                    ))
                    .child(muted("Then state"))
                    .child(
                        small_button(
                            SharedString::from(format!("anim-finish-{index}")),
                            finished_label,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(
                                "Set state after animation",
                                |t| {
                                    if let Some(a) = t.animations.get_mut(index) {
                                        a.finished_state = next_finished;
                                    }
                                },
                                cx,
                            )
                        })),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("anim-play-{index}")),
                            "▶ Preview",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.playing = None;
                            this.toggle_play(Some(index), cx)
                        })),
                    )
                    .child(
                        small_button(SharedString::from(format!("anim-del-{index}")), "✕", true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.fields.retain(|k, _| !k.starts_with("anim:"));
                                this.edit(
                                    "Delete timeline animation",
                                    |t| {
                                        if index < t.animations.len() {
                                            let removed = t.animations.remove(index);
                                            t.states.retain(|(_, b)| {
                                                *b != StateTimeline::Animation(removed.name.clone())
                                            });
                                        }
                                    },
                                    cx,
                                )
                            })),
                    )
                    .into_any_element(),
            );
        }

        let mut state_rows: Vec<AnyElement> = Vec::new();
        for (state, state_name) in &states {
            let state = *state;
            let binding = timeline.state_binding(state).cloned();
            let mut chips: Vec<AnyElement> = Vec::new();
            let mut options: Vec<(String, Option<StateTimeline>)> =
                vec![("No change".into(), None)];
            options.extend(timeline.animations.iter().map(|a| {
                (
                    format!("Run {}", a.name),
                    Some(StateTimeline::Animation(a.name.clone())),
                )
            }));
            let frame_value = match &binding {
                Some(StateTimeline::Frame(f)) => *f,
                _ => self.document.read(cx).frame(),
            };
            options.push(("Hold frame".into(), Some(StateTimeline::Frame(frame_value))));
            for (index, (label, option)) in options.into_iter().enumerate() {
                let on = match (&binding, &option) {
                    (Some(StateTimeline::Frame(_)), Some(StateTimeline::Frame(_))) => true,
                    (a, b) => a == b,
                };
                chips.push(
                    small_button(
                        SharedString::from(format!("bind-{state}-{index}")),
                        label,
                        true,
                    )
                    .when(on, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let option = option.clone();
                        this.edit(
                            "Bind timeline to state",
                            |t| set_state_binding(t, state, option),
                            cx,
                        )
                    }))
                    .into_any_element(),
                );
            }
            if matches!(binding, Some(StateTimeline::Frame(_))) {
                let field = self.field(
                    &format!("state:{state}:frame"),
                    fmt(frame_value),
                    window,
                    cx,
                );
                chips.push(field_box(field, 50.).into_any_element());
            }
            state_rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .w(px(110.))
                            .text_color(theme::text())
                            .child(state_name.clone()),
                    )
                    .children(chips)
                    .into_any_element(),
            );
        }

        div()
            .id("timeline-settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .text_xs()
            .child(heading(&format!("Timeline {}", timeline.name)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(muted("Start frame"))
                    .child(field_box(start, 50.))
                    .child(muted("End frame"))
                    .child(field_box(end, 50.))
                    .child(
                        small_button(
                            "timeline-enabled",
                            if enabled {
                                "☑ Enabled"
                            } else {
                                "☐ Enabled"
                            },
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit("Enable timeline", |t| t.enabled = !enabled, cx)
                        })),
                    )
                    .child(muted("Current frame"))
                    .child(field_box(binding, 160.)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(heading("Animations"))
                    .child(
                        small_button("anim-add", "+ Animation", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                let scene = this.document.read(cx).scene().clone();
                                this.edit(
                                    "Add timeline animation",
                                    |t| {
                                        let mut n = t.animations.len() + 1;
                                        let name = loop {
                                            let name = format!("timelineAnimation{n}");
                                            if !scene.name_in_use(&name)
                                                && !t.names().any(|x| x == name)
                                            {
                                                break name;
                                            }
                                            n += 1;
                                        };
                                        t.animations.push(TimelineAnimation::new(
                                            name,
                                            t.start_frame,
                                            t.end_frame,
                                        ));
                                    },
                                    cx,
                                )
                            },
                        )),
                    ),
            )
            .children(animation_rows)
            .when(timeline.animations.is_empty(), |el| {
                el.child(muted(
                    "No animations: add one to play the timeline in the app.",
                ))
            })
            .child(heading("Bind to states"))
            .children(state_rows)
            .when(states.is_empty(), |el| {
                el.child(muted("Add states in the States view to bind them."))
            })
    }
}

type AnimationEdit = Box<dyn FnOnce(&mut TimelineAnimation)>;

#[derive(Clone, Copy)]
enum Jump {
    Start,
    Previous,
    Next,
    End,
}

/// Moves the keyframe at `key` to `frame` in `timeline`. Refuses (returns `false`) when
/// another keyframe of the same track is already there.
fn move_keyframe(timeline: &mut Model, key: &KeyRef, frame: f64) -> bool {
    let Some(group) = timeline.group_mut(key.target, &key.property) else {
        return false;
    };
    if !scene::same_frame(frame, key.frame) && group.at(frame).is_some() {
        return false;
    }
    let Some(keyframe) = group
        .keyframes
        .iter_mut()
        .find(|k| scene::same_frame(k.frame, key.frame))
    else {
        return false;
    };
    keyframe.frame = frame;
    group.sort();
    true
}

fn set_state_binding(timeline: &mut Model, state: StateId, binding: Option<StateTimeline>) {
    timeline.states.retain(|(s, _)| *s != state);
    if let Some(binding) = binding {
        timeline.states.push((state, binding));
    }
}

fn field_box(field: Entity<TextField>, width: f32) -> impl IntoElement {
    div()
        .w(px(width))
        .h(px(18.))
        .flex_none()
        .rounded_sm()
        .bg(theme::field_bg())
        .child(field)
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let timeline = self.current(cx);
        let toolbar = self
            .toolbar(timeline.as_ref(), window, cx)
            .into_any_element();
        let root = div()
            .key_context("Timeline")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::toggle_playback))
            .on_action(cx.listener(Self::delete_selected))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            // A quick click can release before the drag tracker is mounted.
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
            .bg(theme::panel_bg())
            .child(toolbar);
        let Some(timeline) = timeline else {
            return root.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("No timeline. Add one to animate properties with keyframes."),
            );
        };
        let body = if self.show_settings {
            self.settings(&timeline, window, cx).into_any_element()
        } else {
            self.tracks(&timeline, cx).into_any_element()
        };
        let details = self.keyframe_details(&timeline, window, cx);
        root.child(body)
            .children(details)
            .when(self.drag.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_drag_move,
                    Self::on_drag_end,
                ))
            })
    }
}
