//! Transitions view: the transitions between states, each with the states it goes from
//! and to and a bar per animated property. Drag a bar to change when it starts, drag its
//! ends to change its duration, and pick an easing for the selected bar.

use gpui::{
    div, prelude::*, px, AnyElement, Context, CursorStyle, Entity, FontWeight, IntoElement,
    MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription, Window,
};
use scene::{Easing, Op, SceneDocument, StateId, StateMatch, Transition, TransitionId};

use super::{small_button, track_drag};
use crate::document::{DocEvent, Document};
use crate::easing_editor::{EasingEditor, EasingTarget};
use crate::state_commands as commands;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

const LIST_WIDTH: f32 = 150.;
const LABEL_WIDTH: f32 = 170.;
const HANDLE_WIDTH: f32 = 6.;
/// Bars snap to this many milliseconds while dragged.
const SNAP_MS: f64 = 10.;
const ZOOM_STEPS: &[f32] = &[0.1, 0.2, 0.3, 0.4, 0.6, 0.8, 1.2, 1.6];
const DEFAULT_ZOOM: usize = 3;

#[derive(Clone, Copy, PartialEq)]
enum DragMode {
    Move,
    Start,
    End,
}

struct BarDrag {
    transition: TransitionId,
    index: usize,
    mode: DragMode,
    start_x: Pixels,
    delay: u32,
    duration: u32,
}

/// Fields for the selected bar's delay and duration.
struct BarFields {
    transition: TransitionId,
    index: usize,
    delay: Entity<TextField>,
    duration: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

pub struct TransitionsView {
    document: Entity<Document>,
    easing_editor: Entity<EasingEditor>,
    selected: Option<TransitionId>,
    selected_bar: Option<usize>,
    zoom: usize,
    drag: Option<BarDrag>,
    fields: Option<BarFields>,
    _subscription: Subscription,
}

impl TransitionsView {
    pub fn new(
        document: Entity<Document>,
        easing_editor: Entity<EasingEditor>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&document, |this, _, _: &DocEvent, cx| {
            this.sync_fields(cx);
            cx.notify();
        });
        Self {
            document,
            easing_editor,
            selected: None,
            selected_bar: None,
            zoom: DEFAULT_ZOOM,
            drag: None,
            fields: None,
            _subscription: subscription,
        }
    }

    fn px_per_ms(&self) -> f32 {
        ZOOM_STEPS[self.zoom]
    }

    /// The selected transition, falling back to the first when it is gone.
    fn current(&mut self, cx: &Context<Self>) -> Option<TransitionId> {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let group = doc.state_group();
        if self
            .selected
            .is_none_or(|id| scene.transition(id).is_none_or(|t| t.group != group))
        {
            self.selected = scene.transitions_in(group).next().map(|t| t.id);
            self.selected_bar = None;
        }
        let count = self
            .selected
            .and_then(|id| scene.transition(id))
            .map_or(0, |t| t.animations.len());
        if self.selected_bar.is_some_and(|ix| ix >= count) {
            self.selected_bar = None;
        }
        self.selected
    }

    fn edit(
        &mut self,
        id: TransitionId,
        label: &str,
        edit: impl FnOnce(&mut Transition, &SceneDocument),
        cx: &mut Context<Self>,
    ) {
        commands::edit_transition(&self.document, id, label, edit, cx);
    }

    fn bar_values(&self, cx: &Context<Self>) -> Option<(String, String)> {
        let fields = self.fields.as_ref()?;
        let animation = self
            .document
            .read(cx)
            .scene()
            .transition(fields.transition)?
            .animations
            .get(fields.index)?;
        Some((animation.delay.to_string(), animation.duration.to_string()))
    }

    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let Some((delay, duration)) = self.bar_values(cx) else {
            return;
        };
        let fields = self.fields.as_ref().expect("checked by bar_values");
        for (field, text) in [
            (fields.delay.clone(), delay),
            (fields.duration.clone(), duration),
        ] {
            field.update(cx, |field, cx| {
                if !field.is_dirty() {
                    field.set_text(text, cx);
                }
            });
        }
    }

    /// Keeps the delay and duration fields on the selected bar.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.selected.zip(self.selected_bar);
        let current = self.fields.as_ref().map(|f| (f.transition, f.index));
        if target == current {
            return;
        }
        let Some((transition, index)) = target else {
            self.fields = None;
            return;
        };
        let field = |cx: &mut Context<Self>, window: &mut Window| {
            cx.new(|cx| TextField::new("", window, cx))
        };
        let delay = field(cx, window);
        let duration = field(cx, window);
        let commit = move |is_delay: bool| {
            move |this: &mut Self,
                  field: Entity<TextField>,
                  event: &TextFieldEvent,
                  cx: &mut Context<Self>| {
                let TextFieldEvent::Commit(text) = event;
                match text.trim().trim_end_matches("ms").trim().parse::<u32>() {
                    Ok(value) => this.edit(
                        transition,
                        if is_delay {
                            "Set delay"
                        } else {
                            "Set duration"
                        },
                        |t, _| {
                            if let Some(a) = t.animations.get_mut(index) {
                                if is_delay {
                                    a.delay = value;
                                } else {
                                    a.duration = value;
                                }
                            }
                        },
                        cx,
                    ),
                    Err(_) => this.document.update(cx, |doc, cx| {
                        doc.report_error(
                            format!("\"{}\" is not a number of milliseconds", text.trim()),
                            cx,
                        )
                    }),
                }
                field.update(cx, |f, cx| f.set_text(f.text().to_string(), cx));
                this.sync_fields(cx);
            }
        };
        let subscriptions = [
            cx.subscribe(&delay, commit(true)),
            cx.subscribe(&duration, commit(false)),
        ];
        self.fields = Some(BarFields {
            transition,
            index,
            delay,
            duration,
            _subscriptions: subscriptions,
        });
        self.sync_fields(cx);
    }

    /// Commits typed but not entered delay or duration, such as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let (transition, index) = (fields.transition, fields.index);
        let read = |field: &Entity<TextField>, cx: &Context<Self>| {
            let field = field.read(cx);
            field
                .is_dirty()
                .then(|| field.text().trim().parse::<u32>().ok())
                .flatten()
        };
        let delay = read(&fields.delay, cx);
        let duration = read(&fields.duration, cx);
        if delay.is_some() || duration.is_some() {
            self.edit(
                transition,
                "Set timing",
                |t, _| {
                    if let Some(a) = t.animations.get_mut(index) {
                        a.delay = delay.unwrap_or(a.delay);
                        a.duration = duration.unwrap_or(a.duration);
                    }
                },
                cx,
            );
        }
        self.sync_fields(cx);
    }

    // Dragging bars: one gesture from mouse down to mouse up, so one undo step.

    fn begin_drag(
        &mut self,
        transition: TransitionId,
        index: usize,
        mode: DragMode,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.selected_bar = Some(index);
        let Some(animation) = self
            .document
            .read(cx)
            .scene()
            .transition(transition)
            .and_then(|t| t.animations.get(index))
        else {
            return;
        };
        self.drag = Some(BarDrag {
            transition,
            index,
            mode,
            start_x: event.position.x,
            delay: animation.delay,
            duration: animation.duration,
        });
        let label = match mode {
            DragMode::Move => "Move bar",
            DragMode::Start | DragMode::End => "Resize bar",
        };
        self.document
            .update(cx, |doc, cx| doc.begin_gesture(label, cx));
        cx.notify();
    }

    fn on_drag_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        if !self.document.read(cx).gesture_active() {
            // Escape cancelled it.
            self.drag = None;
            cx.notify();
            return;
        }
        let dx = f32::from(position.x - drag.start_x) as f64 / self.px_per_ms() as f64;
        let snap = |ms: f64| ((ms / SNAP_MS).round() * SNAP_MS).max(0.) as u32;
        let (delay, duration) = match drag.mode {
            DragMode::Move => (snap(drag.delay as f64 + dx), drag.duration),
            DragMode::End => (
                drag.delay,
                snap(drag.duration as f64 + dx).max(SNAP_MS as u32),
            ),
            DragMode::Start => {
                let end = drag.delay + drag.duration;
                let delay = snap(drag.delay as f64 + dx).min(end.saturating_sub(SNAP_MS as u32));
                (delay, end - delay)
            }
        };
        let (id, index) = (drag.transition, drag.index);
        self.document.update(cx, |doc, cx| {
            // Previews replace each other, so start from the transition as it was.
            let Some(mut transition) = doc.scene().transition(id).cloned() else {
                return;
            };
            let Some(animation) = transition.animations.get_mut(index) else {
                return;
            };
            if animation.delay == delay && animation.duration == duration {
                return;
            }
            animation.delay = delay;
            animation.duration = duration;
            let _ = doc.preview(vec![Op::SetTransition { transition }], cx);
        });
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
            cx.notify();
        }
    }

    // Rendering.

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let group = doc.state_group();
        let rows: Vec<AnyElement> = scene
            .transitions_in(group)
            .enumerate()
            .map(|(ix, t)| {
                let id = t.id;
                let selected = self.selected == Some(id);
                let name = t
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Transition {}", ix + 1));
                div()
                    .id(SharedString::from(format!("transition-row-{id}")))
                    .h(theme::ROW_HEIGHT)
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(theme::text())
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme::selection()))
                    .hover(|s| s.bg(theme::header_bg()))
                    .child(name)
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(format!("{} ms", t.duration())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(id);
                        this.selected_bar = None;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let has_selection = self.selected.is_some();
        div()
            .w(px(LIST_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .gap_1()
                    .p_1()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        small_button("transition-add", "+ Add", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(id) = commands::add_transition(&this.document, cx) {
                                    this.selected = Some(id);
                                    this.selected_bar = None;
                                }
                            },
                        )),
                    )
                    .child(
                        small_button("transition-delete", "Delete", has_selection).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(id) = this.selected.take() {
                                    commands::remove_transition(&this.document, id, cx);
                                }
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("transition-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(scene.transitions_in(group).next().is_none(), |list| {
                        list.child(
                            div()
                                .p_2()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child("No transitions yet"),
                        )
                    }),
            )
    }

    /// Chips choosing which states one end of the transition matches.
    fn endpoint(
        &self,
        id: TransitionId,
        is_from: bool,
        matched: &StateMatch,
        states: &[(StateId, String)],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let end = if is_from { "from" } else { "to" };
        let mut chips: Vec<AnyElement> = Vec::new();
        let any = matches!(matched, StateMatch::Any);
        chips.push(
            small_button(SharedString::from(format!("{end}-any")), "Any", true)
                .when(any, |b| b.bg(theme::selection()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(
                        id,
                        "Set transition states",
                        |t, _| {
                            *endpoint_mut(t, is_from) = StateMatch::Any;
                        },
                        cx,
                    );
                }))
                .into_any_element(),
        );
        let options = std::iter::once((None, "Base".to_string()))
            .chain(states.iter().map(|(sid, name)| (Some(*sid), name.clone())));
        for (state, name) in options {
            let on = !any && matched.matches(state);
            let key = state.map_or("base".to_string(), |s| s.to_string());
            chips.push(
                small_button(SharedString::from(format!("{end}-{key}")), name, true)
                    .when(on, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(
                            id,
                            "Set transition states",
                            |t, _| {
                                let current = endpoint_mut(t, is_from);
                                *current = current.toggled(state);
                            },
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w(px(32.))
                    .text_color(theme::text_muted())
                    .child(if is_from { "From" } else { "To" }),
            )
            .children(chips)
    }

    fn tick_step(&self) -> u32 {
        // About one label every 60 pixels, on a round number of milliseconds.
        let target = 60. / self.px_per_ms();
        [50, 100, 200, 250, 500, 1000, 2000]
            .into_iter()
            .find(|step| *step as f32 >= target)
            .unwrap_or(5000)
    }

    fn timeline(&self, transition: &Transition, cx: &mut Context<Self>) -> impl IntoElement {
        let scene = self.document.read(cx).scene();
        let targets: Vec<String> = transition
            .animations
            .iter()
            .map(|animation| match animation.target {
                Some(t) => scene
                    .item(t)
                    .map_or("(deleted)".to_string(), |item| item.name.clone()),
                None => "any item".to_string(),
            })
            .collect();
        let scale = self.px_per_ms();
        let end = transition.duration().max(1000) + 500;
        let step = self.tick_step();
        let ruler = div()
            .flex()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(div().w(px(LABEL_WIDTH)).flex_none())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(end as f32 * scale))
                    .text_xs()
                    .text_color(theme::text_muted())
                    .children((0..=end).step_by(step as usize).map(|ms| {
                        div()
                            .absolute()
                            .left(px(ms as f32 * scale))
                            .top(px(3.))
                            .pl_1()
                            .border_l_1()
                            .border_color(theme::text_muted())
                            .child(format!("{ms}"))
                    })),
            );

        let id = transition.id;
        let rows: Vec<AnyElement> = transition
            .animations
            .iter()
            .enumerate()
            .map(|(index, animation)| {
                let target = &targets[index];
                let property = if animation.property.is_empty() {
                    "every property"
                } else {
                    animation.property.as_str()
                };
                let selected = self.selected_bar == Some(index);
                let key = |what: &str| SharedString::from(format!("bar-{what}-{index}"));
                let handle = |what: &str, mode: DragMode, cx: &mut Context<Self>| {
                    div()
                        .id(key(what))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .w(px(HANDLE_WIDTH))
                        .when(mode == DragMode::Start, |h| h.left_0())
                        .when(mode == DragMode::End, |h| h.right_0())
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.begin_drag(id, index, mode, event, cx)
                            }),
                        )
                };
                let bar = div()
                    .id(key("body"))
                    .absolute()
                    .top(px(4.))
                    .bottom(px(4.))
                    .left(px(animation.delay as f32 * scale))
                    .w(px(
                        (animation.duration as f32 * scale).max(HANDLE_WIDTH * 2.)
                    ))
                    .rounded_sm()
                    .bg(if selected {
                        theme::bar_selected()
                    } else {
                        theme::bar()
                    })
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.begin_drag(id, index, DragMode::Move, event, cx)
                        }),
                    )
                    .child(handle("start", DragMode::Start, cx))
                    .child(handle("end", DragMode::End, cx));
                div()
                    .flex()
                    .h(theme::ROW_HEIGHT)
                    .border_b_1()
                    .border_color(theme::header_bg())
                    .child(
                        div()
                            .id(key("label"))
                            .w(px(LABEL_WIDTH))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .text_xs()
                            .text_color(theme::text())
                            .cursor_pointer()
                            .when(selected, |l| l.bg(theme::selection()))
                            .child(format!("{target} · {property}"))
                            .child(
                                div()
                                    .id(key("remove"))
                                    .text_color(theme::text_muted())
                                    .hover(|s| s.text_color(theme::text()))
                                    .child("×")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.selected_bar = None;
                                        this.edit(
                                            id,
                                            "Remove animation",
                                            |t, _| {
                                                if index < t.animations.len() {
                                                    t.animations.remove(index);
                                                }
                                            },
                                            cx,
                                        );
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_bar = Some(index);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(end as f32 * scale))
                            .child(bar),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .id("transition-tracks")
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .child(ruler)
            .children(rows)
            .when(transition.animations.is_empty(), |el| {
                el.child(
                    div()
                        .p_2()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("No animated properties. Add the properties the states change."),
                )
            })
    }

    fn bar_details(&self, transition: &Transition, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = self.selected_bar?;
        let animation = transition.animations.get(index)?;
        let fields = self.fields.as_ref()?;
        let id = transition.id;
        let field = |field: Entity<TextField>| {
            div()
                .w(px(56.))
                .h(px(18.))
                .rounded_sm()
                .bg(theme::field_bg())
                .child(field)
        };
        // Step through the presets; a custom curve from the file steps into them.
        let position = Easing::PRESETS
            .iter()
            .position(|name| animation.easing == Easing::Type((*name).into()));
        let count = Easing::PRESETS.len();
        let step = |delta: isize| {
            let next = match position {
                Some(ix) => (ix as isize + delta).rem_euclid(count as isize) as usize,
                None => 0,
            };
            Easing::Type(Easing::PRESETS[next].into())
        };
        let easing_button =
            |key: &'static str, label: &'static str, easing: Easing, cx: &mut Context<Self>| {
                small_button(key, label, true).on_click(cx.listener(move |this, _, _, cx| {
                    let easing = easing.clone();
                    this.edit(
                        id,
                        "Set easing",
                        |t, _| {
                            if let Some(a) = t.animations.get_mut(index) {
                                a.easing = easing;
                            }
                        },
                        cx,
                    );
                }))
            };
        let previous = easing_button("easing-prev", "◀", step(-1), cx);
        let next = easing_button("easing-next", "▶", step(1), cx);
        let easing_label = div()
            .min_w(px(84.))
            .px_1()
            .text_color(theme::text())
            .child(animation.easing.label());
        let muted = |text: &'static str| div().text_color(theme::text_muted()).child(text);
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
                .child(muted("Delay"))
                .child(field(fields.delay.clone()))
                .child(muted("ms   Duration"))
                .child(field(fields.duration.clone()))
                .child(muted("ms   Easing"))
                .child(previous)
                .child(easing_label)
                .child(next)
                .child(
                    small_button("easing-edit", "Edit curve…", true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.easing_editor.update(cx, |editor, cx| {
                                editor.open(
                                    EasingTarget::TransitionBar {
                                        transition: id,
                                        index,
                                    },
                                    cx,
                                )
                            })
                        },
                    )),
                )
                .into_any_element(),
        )
    }
}

fn endpoint_mut(transition: &mut Transition, is_from: bool) -> &mut StateMatch {
    if is_from {
        &mut transition.from
    } else {
        &mut transition.to
    }
}

impl Render for TransitionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.current(cx);
        self.ensure_fields(window, cx);
        let root = div()
            .flex()
            .size_full()
            .bg(theme::panel_bg())
            .child(self.list(cx));
        let Some(transition) =
            current.and_then(|id| self.document.read(cx).scene().transition(id).cloned())
        else {
            return root.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Add a transition to animate the changes between states."),
            );
        };
        let id = transition.id;
        let states: Vec<(StateId, String)> = self
            .document
            .read(cx)
            .scene()
            .states_in(transition.group)
            .map(|s| (s.id, s.name.clone()))
            .collect();
        let missing = {
            let scene = self.document.read(cx).scene();
            commands::changed_animations(scene, &transition)
                .into_iter()
                .filter(|a| {
                    !transition
                        .animations
                        .iter()
                        .any(|b| b.target == a.target && b.property == a.property)
                })
                .count()
        };
        let reversible = transition.reversible;
        let zoom = self.zoom;
        let header = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(self.endpoint(id, true, &transition.from, &states, cx))
            .child(self.endpoint(id, false, &transition.to, &states, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        small_button(
                            "transition-reversible",
                            if reversible {
                                "☑ Reversible"
                            } else {
                                "☐ Reversible"
                            },
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(id, "Set reversible", |t, _| t.reversible = !reversible, cx);
                        })),
                    )
                    .child(
                        small_button(
                            "transition-add-changed",
                            format!("+ Changed properties ({missing})"),
                            missing > 0,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(
                                id,
                                "Add animations",
                                |t, scene| {
                                    for a in commands::changed_animations(scene, t) {
                                        let present = t.animations.iter().any(|b| {
                                            b.target == a.target && b.property == a.property
                                        });
                                        if !present {
                                            t.animations.push(a);
                                        }
                                    }
                                },
                                cx,
                            );
                        })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} ms", transition.duration())),
                    )
                    .child(
                        small_button("zoom-out", "−", zoom > 0).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.zoom = this.zoom.saturating_sub(1);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        small_button("zoom-in", "+", zoom + 1 < ZOOM_STEPS.len()).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.zoom = (this.zoom + 1).min(ZOOM_STEPS.len() - 1);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        let details = self.bar_details(&transition, cx);
        root.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(header)
                .child(self.timeline(&transition, cx))
                .children(details),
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
