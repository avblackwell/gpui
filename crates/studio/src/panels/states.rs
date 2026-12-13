//! States view: a card for the base state and each named state. Click a card to edit in
//! that state. Each card edits the state's name, its `when` condition and the state it
//! extends, marks the default state, and clones, reorders or deletes the state.

use std::collections::HashMap;

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, FontWeight, IntoElement, Render,
    SharedString, Subscription, Window,
};
use scene::{ItemId, StateId};

use super::small_button;
use crate::document::{DocEvent, Document};
use crate::state_commands as commands;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

const CARD_WIDTH: f32 = 200.;

/// Text fields for one state's card.
struct CardFields {
    name: Entity<TextField>,
    when: Entity<TextField>,
    _subscriptions: [Subscription; 2],
}

pub struct StatesView {
    document: Entity<Document>,
    fields: HashMap<StateId, CardFields>,
    /// The card whose "extends" chooser is open.
    choosing_extend: Option<StateId>,
    _subscription: Subscription,
}

impl StatesView {
    pub fn new(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        // Undo, redo or an edit elsewhere: fields without a pending edit show the new text.
        let subscription = cx.subscribe(&document, |this, _, _: &DocEvent, cx| {
            this.sync_fields(cx);
            cx.notify();
        });
        Self {
            document,
            fields: HashMap::new(),
            choosing_extend: None,
            _subscription: subscription,
        }
    }

    /// Creates fields for new states and drops those of removed ones.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let states: Vec<(StateId, String, String)> = self
            .document
            .read(cx)
            .scene()
            .states()
            .iter()
            .map(|s| {
                let when = s.when.as_ref().map_or(String::new(), |w| w.source.clone());
                (s.id, s.name.clone(), when)
            })
            .collect();
        self.fields
            .retain(|id, _| states.iter().any(|(state, ..)| state == id));
        for (id, name, when) in states {
            if self.fields.contains_key(&id) {
                continue;
            }
            let name = cx.new(|cx| TextField::new(name, window, cx));
            let when = cx.new(|cx| {
                let mut field = TextField::new(when, window, cx);
                field.set_placeholder("always off");
                field
            });
            let subscriptions = [
                cx.subscribe(&name, move |this, field, event: &TextFieldEvent, cx| {
                    let TextFieldEvent::Commit(text) = event;
                    let text = text.trim().to_string();
                    let _ = commands::edit_state(&this.document, id, |s| s.name = text, cx);
                    this.reset_field(&field, cx);
                }),
                cx.subscribe(&when, move |this, field, event: &TextFieldEvent, cx| {
                    let TextFieldEvent::Commit(text) = event;
                    let when = commands::when_from_text(text);
                    let _ = commands::edit_state(&this.document, id, |s| s.when = when, cx);
                    this.reset_field(&field, cx);
                }),
            ];
            self.fields.insert(
                id,
                CardFields {
                    name,
                    when,
                    _subscriptions: subscriptions,
                },
            );
        }
    }

    /// After a commit, shows what the document holds, so a refused edit snaps back.
    fn reset_field(&mut self, field: &Entity<TextField>, cx: &mut Context<Self>) {
        field.update(cx, |field, cx| field.set_text(field.text().to_string(), cx));
        self.sync_fields(cx);
    }

    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let updates: Vec<_> = self
            .fields
            .iter()
            .filter_map(|(id, fields)| {
                let state = doc.scene().state(*id)?;
                let when = state
                    .when
                    .as_ref()
                    .map_or(String::new(), |w| w.source.clone());
                Some([
                    (fields.name.clone(), state.name.clone()),
                    (fields.when.clone(), when),
                ])
            })
            .flatten()
            .collect();
        for (field, text) in updates {
            field.update(cx, |field, cx| {
                if !field.is_dirty() {
                    field.set_text(text, cx);
                }
            });
        }
    }

    /// Commits text typed into a card but not yet entered, such as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let drafts: Vec<_> = self
            .fields
            .iter()
            .flat_map(|(id, f)| [(*id, true, f.name.clone()), (*id, false, f.when.clone())])
            .filter_map(|(id, is_name, field)| {
                let field = field.read(cx);
                field
                    .is_dirty()
                    .then(|| (id, is_name, field.text().to_string()))
            })
            .collect();
        for (id, is_name, text) in drafts {
            let _ = commands::edit_state(
                &self.document,
                id,
                |s| {
                    if is_name {
                        s.name = text.trim().to_string();
                    } else {
                        s.when = commands::when_from_text(&text);
                    }
                },
                cx,
            );
        }
        self.sync_fields(cx);
    }

    fn card_frame(id: impl Into<SharedString>, active: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .w(px(CARD_WIDTH))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(if active {
                theme::accent()
            } else {
                theme::border()
            })
            .bg(if active {
                theme::selection()
            } else {
                theme::header_bg()
            })
            .text_xs()
            .text_color(theme::text())
            .cursor_pointer()
    }

    fn star(
        id: impl Into<SharedString>,
        is_default: bool,
        enabled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex_none()
            .w(px(16.))
            .text_color(if is_default {
                theme::default_marker()
            } else {
                theme::text_muted()
            })
            .when(enabled, |star| star.cursor_pointer())
            .child(if is_default { "★" } else { "☆" })
    }

    fn field_box(field: Entity<TextField>) -> impl IntoElement {
        div()
            .flex_1()
            .min_w_0()
            .h(px(18.))
            .rounded_sm()
            .bg(theme::field_bg())
            .child(field)
    }

    fn label(text: &'static str) -> impl IntoElement {
        div()
            .w(px(48.))
            .flex_none()
            .whitespace_nowrap()
            .text_color(theme::text_muted())
            .child(text)
    }

    /// The state groups: the root's own states, each StateGroup, adding a group and
    /// deleting the shown one.
    fn groups_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let current = doc.state_group();
        let mut groups: Vec<(Option<ItemId>, String)> = vec![(None, "Default".into())];
        groups.extend(
            scene
                .state_groups()
                .into_iter()
                .filter_map(|id| Some((Some(id), scene.item(id)?.name.clone()))),
        );
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(div().text_color(theme::text_muted()).child("State group"));
        for (ix, (group, name)) in groups.into_iter().enumerate() {
            bar = bar.child(
                small_button(("state-group", ix), name, true)
                    .when(group == current, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.document
                            .update(cx, |doc, cx| doc.set_state_group(group, cx))
                    })),
            );
        }
        bar =
            bar.child(small_button("state-group-add", "+ Group", true).on_click(
                cx.listener(|this, _, _, cx| commands::add_state_group(&this.document, cx)),
            ));
        if let Some(group) = current {
            bar = bar.child(div().flex_1()).child(
                small_button("state-group-remove", "Delete Group", true).on_click(cx.listener(
                    move |this, _, _, cx| commands::remove_state_group(&this.document, group, cx),
                )),
            );
        }
        bar.into_any_element()
    }

    fn base_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let active = doc.active_state().is_none();
        let group = doc.state_group();
        let is_default = match group {
            None => scene.default_state().is_none(),
            Some(_) => group_default(scene, group).is_none(),
        };
        let editable = group.is_some() || scene.default_state_editable();
        Self::card_frame("state-card-base", active)
            .on_click(cx.listener(|this, _, _, cx| {
                this.document
                    .update(cx, |doc, cx| doc.set_active_state(None, cx))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Self::star("state-default-base", is_default, editable).on_click(
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                match this.document.read(cx).state_group() {
                                    Some(group) => {
                                        commands::set_group_default(&this.document, group, None, cx)
                                    }
                                    None => commands::set_default_state(&this.document, None, cx),
                                }
                            }),
                        ),
                    )
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Base")),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(format!("{} items", scene.item_count())),
            )
            .child(div().text_color(theme::text_muted()).child(if is_default {
                "The scene starts here"
            } else {
                "Click ☆ to start here"
            }))
            .into_any_element()
    }

    fn state_card(&self, index: usize, id: StateId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let state = scene.state(id)?;
        let fields = self.fields.get(&id)?;
        let active = doc.active_state() == Some(id);
        let group = state.group;
        let is_default = match group {
            None => scene.default_state() == Some(id),
            Some(_) => group_default(scene, group) == Some(id),
        };
        let editable = group.is_some() || scene.default_state_editable();
        let count = scene.states_in(group).count();
        let own = state.overrides.len();
        let inherited = scene
            .state_chain(Some(id))
            .into_iter()
            .skip(1)
            .filter_map(|s| scene.state(s))
            .flat_map(|s| s.overrides.keys())
            .filter(|key| !state.overrides.contains_key(*key))
            .count();
        let extend_name = state
            .extend
            .and_then(|e| scene.state(e))
            .map(|s| s.name.clone());
        let key = |what: &str| SharedString::from(format!("state-{what}-{id}"));

        let mut changes = format!("{own} change{}", if own == 1 { "" } else { "s" });
        if inherited > 0 {
            changes += &format!(" · {inherited} inherited");
        }

        let extend_row: AnyElement = if self.choosing_extend == Some(id) {
            let mut options = vec![("None".to_string(), None)];
            options.extend(
                commands::extend_candidates(scene, id)
                    .into_iter()
                    .map(|(sid, name)| (name, Some(sid))),
            );
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(options.into_iter().enumerate().map(|(ix, (name, target))| {
                    small_button(SharedString::from(format!("extend-{id}-{ix}")), name, true)
                        .when(target == state.extend, |b| b.bg(theme::selection()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.choosing_extend = None;
                            let _ =
                                commands::edit_state(&this.document, id, |s| s.extend = target, cx);
                        }))
                }))
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Self::label("extends"))
                .child(
                    div()
                        .id(key("extend"))
                        .flex_1()
                        .px_1()
                        .rounded_sm()
                        .bg(theme::field_bg())
                        .text_color(if extend_name.is_some() {
                            theme::text()
                        } else {
                            theme::text_muted()
                        })
                        .hover(|s| s.bg(theme::panel_bg()))
                        .child(format!(
                            "{}  ▾",
                            extend_name.unwrap_or_else(|| "nothing".into())
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.choosing_extend = Some(id);
                            cx.notify();
                        })),
                )
                .into_any_element()
        };

        let button = |what: &str, label: &'static str, enabled: bool| {
            small_button(key(what), label, enabled)
        };
        let actions = div()
            .flex()
            .gap_1()
            .child(
                button("left", "◀", index > 0).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    commands::move_state(&this.document, id, -1, cx);
                })),
            )
            .child(
                button("right", "▶", index + 1 < count).on_click(cx.listener(
                    move |this, _, _, cx| {
                        cx.stop_propagation();
                        commands::move_state(&this.document, id, 1, cx);
                    },
                )),
            )
            .child(div().flex_1())
            .child(
                button("clone", "Clone", true).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    commands::clone_state(&this.document, id, cx);
                })),
            )
            .child(button("delete", "Delete", true).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    commands::remove_state(&this.document, id, cx);
                },
            )));

        Some(
            Self::card_frame(key("card"), active)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.document
                        .update(cx, |doc, cx| doc.set_active_state(Some(id), cx))
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Self::star(key("default"), is_default, editable).on_click(
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let target = (!is_default).then_some(id);
                                match group {
                                    Some(group) => commands::set_group_default(
                                        &this.document,
                                        group,
                                        target,
                                        cx,
                                    ),
                                    None => commands::set_default_state(&this.document, target, cx),
                                }
                            }),
                        ))
                        .child(Self::field_box(fields.name.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Self::label("when"))
                        .child(Self::field_box(fields.when.clone())),
                )
                .child(extend_row)
                .child(div().text_color(theme::text_muted()).child(changes))
                .child(actions)
                .into_any_element(),
        )
    }
}

impl Render for StatesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_fields(window, cx);
        if self
            .choosing_extend
            .is_some_and(|id| self.document.read(cx).scene().state(id).is_none())
        {
            self.choosing_extend = None;
        }
        let doc = self.document.read(cx);
        let ids: Vec<StateId> = doc
            .scene()
            .states_in(doc.state_group())
            .map(|s| s.id)
            .collect();
        let groups_bar = self.groups_bar(cx);
        let mut cards = vec![self.base_card(cx)];
        for (index, id) in ids.into_iter().enumerate() {
            cards.extend(self.state_card(index, id, cx));
        }
        let add = div()
            .id("state-add")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(64.))
            .text_xs()
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .text_color(theme::text_muted())
            .cursor_pointer()
            .hover(|s| s.bg(theme::header_bg()).text_color(theme::text()))
            .child("+ State")
            .on_click(cx.listener(|this, _, _, cx| commands::add_state(&this.document, cx)));

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(groups_bar)
            .child(
                div()
                    .id("states-view")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .p_2()
                            .children(cards)
                            .child(add.h(px(120.))),
                    ),
            )
    }
}

/// The state a StateGroup starts in, by its `state` property.
fn group_default(scene: &scene::SceneDocument, group: Option<ItemId>) -> Option<StateId> {
    let group = group?;
    match scene.item(group)?.props.get("state") {
        Some(scene::PropValue::String(name)) if !name.is_empty() => {
            scene.find_state_in(Some(group), name).map(|s| s.id)
        }
        _ => None,
    }
}
