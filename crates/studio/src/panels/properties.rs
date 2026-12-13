//! Property editor: the properties of the primary selected item, generated from its type
//! description. Edits go to the current editing context (base or the active state).

use std::collections::HashMap;

use gpui::{
    div, prelude::*, px, Context, CursorStyle, Entity, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, Pixels, Point, Render, Subscription, Window,
};
use scene::{ItemId, Op, PropKind, PropSpec, PropValue};

use super::{panel_header, track_drag};
use crate::document::{DocEvent, Document};
use crate::selection::Selection;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// A drag on a number property's label that scrubs its value.
struct Scrub {
    id: ItemId,
    prop: &'static str,
    start_x: Pixels,
    start: f64,
    step: f64,
}

/// Text fields for the item currently shown.
struct Fields {
    id: ItemId,
    name: Entity<TextField>,
    props: HashMap<&'static str, (Entity<TextField>, PropSpec)>,
    _subscriptions: Vec<Subscription>,
}

pub struct Properties {
    document: Entity<Document>,
    selection: Entity<Selection>,
    fields: Option<Fields>,
    scrub: Option<Scrub>,
    _subscriptions: Vec<Subscription>,
}

/// Kinds edited by typing. Bools and enums are clicked; item references are read-only.
fn edited_as_text(kind: PropKind) -> bool {
    !matches!(kind, PropKind::Bool | PropKind::Enum(_) | PropKind::ItemRef)
}

impl Properties {
    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Drop stale drafts: when the shown item changes underneath (undo, a canvas drag,
        // a state switch), fields without a pending edit show the new values.
        let subscription = cx.subscribe(&document, |this, _, event: &DocEvent, cx| {
            let DocEvent::Changed { touched, .. } = event;
            if this
                .fields
                .as_ref()
                .is_some_and(|fields| touched.contains(&fields.id))
            {
                this.sync_fields(cx);
            }
        });
        // Clicking another item commits pending drafts before the fields are rebuilt.
        let observe = cx.observe(&selection, |this, selection, cx| {
            let primary = selection.read(cx).primary();
            if this
                .fields
                .as_ref()
                .is_some_and(|fields| Some(fields.id) != primary)
            {
                this.commit_drafts(cx);
            }
        });
        Self {
            document,
            selection,
            fields: None,
            scrub: None,
            _subscriptions: vec![subscription, observe],
        }
    }

    fn display(&self, id: ItemId, prop: &str, cx: &gpui::App) -> String {
        self.document
            .read(cx)
            .resolve(id, prop)
            .map(|value| value.display())
            .unwrap_or_default()
    }

    fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let doc = self.document.read(cx);
        let name = doc
            .scene()
            .item(fields.id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let values: Vec<_> = fields
            .props
            .iter()
            .map(|(prop, (field, _))| {
                (
                    field.clone(),
                    doc.resolve(fields.id, prop)
                        .map(|v| v.display())
                        .unwrap_or_default(),
                )
            })
            .collect();
        let name_field = fields.name.clone();
        for (field, value) in values.into_iter().chain([(name_field, name)]) {
            field.update(cx, |field, cx| {
                if !field.is_dirty() {
                    field.set_text(value, cx);
                }
            });
        }
    }

    /// Creates the text fields for `id`'s properties.
    fn build_fields(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let Some(info) = doc.scene().type_info(id).cloned() else {
            self.fields = None;
            return;
        };
        let name = doc
            .scene()
            .item(id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let mut subscriptions = Vec::new();

        let name_field = cx.new(|cx| TextField::new(name, window, cx));
        subscriptions.push(cx.subscribe(
            &name_field,
            move |this, field, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(text) = event;
                this.commit_name(id, &field, text, cx);
            },
        ));

        let mut props = HashMap::new();
        for spec in info.props.iter().filter(|spec| edited_as_text(spec.kind)) {
            let value = self.display(id, spec.name, cx);
            let field = cx.new(|cx| TextField::new(value, window, cx));
            let commit_spec = spec.clone();
            subscriptions.push(cx.subscribe(
                &field,
                move |this, field, event: &TextFieldEvent, cx| {
                    let TextFieldEvent::Commit(text) = event;
                    this.commit_prop(id, &commit_spec, &field, text, cx);
                },
            ));
            props.insert(spec.name, (field, spec.clone()));
        }
        self.fields = Some(Fields {
            id,
            name: name_field,
            props,
            _subscriptions: subscriptions,
        });
    }

    /// Commits every field with a pending edit. Called before the fields are rebuilt for
    /// another item, so clicking elsewhere never loses a half-typed value.
    /// Commits text typed into fields but not yet entered, such as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let id = fields.id;
        // After opening another file the fields may show an item that no longer exists.
        if !self.document.read(cx).scene().contains(id) {
            return;
        }
        let name = fields.name.clone();
        let props: Vec<_> = fields.props.values().cloned().collect();
        let draft = |field: &Entity<TextField>, cx: &Context<Self>| {
            let field = field.read(cx);
            field.is_dirty().then(|| field.text().to_string())
        };
        if let Some(text) = draft(&name, cx) {
            self.commit_name(id, &name, &text, cx);
        }
        for (field, spec) in props {
            if let Some(text) = draft(&field, cx) {
                self.commit_prop(id, &spec, &field, &text, cx);
            }
        }
    }

    fn commit_name(
        &mut self,
        id: ItemId,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim().to_string();
        let _ = self.document.update(cx, |doc, cx| {
            doc.transact(format!("Rename to {text}"), None, cx, |tx| {
                tx.apply(Op::RenameItem {
                    id,
                    name: text.clone(),
                })
            })
        });
        let name = self
            .document
            .read(cx)
            .scene()
            .item(id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        field.update(cx, |field, cx| field.set_text(name, cx));
    }

    fn commit_prop(
        &mut self,
        id: ItemId,
        spec: &PropSpec,
        field: &Entity<TextField>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let (prop, label) = (spec.name, spec.label);
        let parsed = spec.kind.parse(text);
        self.document.update(cx, |doc, cx| match parsed {
            Some(value) => {
                let _ = doc.set_prop(id, prop, Some(value), cx);
            }
            None => doc.report_error(
                format!("\"{}\" is not a valid value for {label}", text.trim()),
                cx,
            ),
        });
        let value = self.display(id, prop, cx);
        field.update(cx, |field, cx| field.set_text(value, cx));
    }

    fn begin_scrub(
        &mut self,
        id: ItemId,
        spec: &PropSpec,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let start = self
            .document
            .read(cx)
            .resolve(id, spec.name)
            .and_then(|v| v.as_f64())
            .unwrap_or(0.);
        let step = if spec.name == "opacity" { 0.01 } else { 1. };
        self.document.update(cx, |doc, cx| {
            doc.begin_gesture(format!("Change {}", spec.label), cx)
        });
        self.scrub = Some(Scrub {
            id,
            prop: spec.name,
            start_x: event.position.x,
            start,
            step,
        });
        cx.notify();
    }

    fn on_scrub_move(&mut self, position: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        let Some(scrub) = &self.scrub else { return };
        if !self.document.read(cx).gesture_active() {
            self.scrub = None;
            cx.notify();
            return;
        }
        let delta = f64::from(f32::from(position.x - scrub.start_x)).round() * scrub.step;
        let mut value = scrub.start + delta;
        if scrub.prop == "opacity" {
            value = (value.clamp(0., 1.) * 100.).round() / 100.;
        }
        let state = self.document.read(cx).active_state();
        let op = Op::SetProp {
            id: scrub.id,
            state,
            prop: scrub.prop.into(),
            value: Some(PropValue::Number(value)),
        };
        let _ = self
            .document
            .update(cx, |doc, cx| doc.preview(vec![op], cx));
    }

    fn on_scrub_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.scrub.take().is_some() {
            self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
            cx.notify();
        }
    }

    fn property_row(
        &self,
        id: ItemId,
        spec: &PropSpec,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let doc = self.document.read(cx);
        let is_set = doc.is_set(id, spec.name);
        let inherited = doc.inherited_from(id, spec.name).is_some();
        let animated = doc.is_animated(id, spec.name);
        let keyed_here = doc
            .timeline()
            .and_then(|t| doc.scene().timeline(t))
            .and_then(|t| t.group(id, spec.name))
            .is_some_and(|g| g.at(doc.frame()).is_some());
        let value = doc.resolve(id, spec.name);
        let prop = spec.name;

        let label = div()
            .id(gpui::SharedString::from(format!("prop-label-{prop}")))
            .w(px(90.))
            .flex_none()
            .text_color(if animated {
                // Animated by the shown timeline: edits write keyframes.
                theme::animated()
            } else if is_set {
                theme::text()
            } else if inherited {
                // Set by a state the active state extends.
                theme::inherited()
            } else {
                theme::text_muted()
            })
            .child(spec.label)
            .when(spec.kind == PropKind::Number, |label| {
                let spec = spec.clone();
                label.cursor(CursorStyle::ResizeLeftRight).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.begin_scrub(id, &spec, event, cx)
                    }),
                )
            });

        let editor = match (spec.kind, &value) {
            (PropKind::Bool, value) => {
                let on = value.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
                clickable_value(prop, if on { "☑  true" } else { "☐  false" }).on_click(
                    cx.listener(move |this, _, _, cx| {
                        let _ = this.document.update(cx, |doc, cx| {
                            doc.set_prop(id, prop, Some(PropValue::Bool(!on)), cx)
                        });
                    }),
                )
            }
            (PropKind::Enum(names), value) => {
                let current = value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let next = names
                    .iter()
                    .position(|name| *name == current)
                    .map_or(names[0], |ix| names[(ix + 1) % names.len()]);
                clickable_value(prop, format!("{current}  ▸")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let _ = this.document.update(cx, |doc, cx| {
                            doc.set_prop(id, prop, Some(PropValue::Enum(next.into())), cx)
                        });
                    },
                ))
            }
            _ => {
                let field = self
                    .fields
                    .as_ref()
                    .and_then(|fields| fields.props.get(prop))
                    .map(|(field, _)| field.clone());
                let swatch = value.as_ref().and_then(|v| v.as_color()).map(|c| {
                    div()
                        .size(px(14.))
                        .flex_none()
                        .rounded_sm()
                        .border_1()
                        .border_color(theme::border())
                        .bg(gpui::Hsla::from(gpui::Rgba {
                            r: c.r,
                            g: c.g,
                            b: c.b,
                            a: c.a,
                        }))
                });
                div()
                    .id(gpui::SharedString::from(format!("prop-value-{prop}")))
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_1()
                    .h(px(18.))
                    .children(swatch)
                    .children(field)
            }
        };

        let reset = div()
            .id(gpui::SharedString::from(format!("prop-reset-{prop}")))
            .w(px(14.))
            .flex_none()
            .text_color(theme::text_muted())
            .when(is_set, |reset| {
                reset
                    .child("↺")
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this
                            .document
                            .update(cx, |doc, cx| doc.set_prop(id, prop, None, cx));
                    }))
            });

        // Insert Keyframe: a keyframe at the playhead with the value shown now.
        let keyframe = div()
            .id(gpui::SharedString::from(format!("prop-keyframe-{prop}")))
            .w(px(12.))
            .flex_none()
            .cursor_pointer()
            .text_color(if keyed_here {
                theme::animated()
            } else if animated {
                theme::text()
            } else {
                theme::text_muted()
            })
            .hover(|style| style.text_color(theme::animated()))
            .child(if keyed_here { "◆" } else { "◇" })
            .on_click(cx.listener(move |this, _, _, cx| {
                crate::timeline_commands::insert_keyframe(&this.document, id, prop, cx);
            }));

        div()
            .flex()
            .items_center()
            .h(theme::ROW_HEIGHT)
            .px_2()
            .gap_2()
            .text_xs()
            .child(label)
            .child(editor)
            .child(keyframe)
            .child(reset)
    }
}

fn clickable_value(
    prop: &'static str,
    text: impl Into<gpui::SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::SharedString::from(format!("prop-value-{prop}")))
        .flex_1()
        .h(px(18.))
        .px_1()
        .flex()
        .items_center()
        .bg(theme::field_bg())
        .border_1()
        .border_color(theme::border())
        .rounded_sm()
        .text_color(theme::text())
        .cursor_pointer()
        .child(text.into())
}

impl Render for Properties {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let primary = self
            .selection
            .read(cx)
            .primary()
            .filter(|id| self.document.read(cx).scene().contains(*id));
        if primary != self.fields.as_ref().map(|fields| fields.id) {
            match primary {
                Some(id) => self.build_fields(id, window, cx),
                None => self.fields = None,
            }
        }

        let root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header("Properties"));
        let (Some(id), Some(fields)) = (primary, self.fields.as_ref()) else {
            return root.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Nothing selected"),
            );
        };
        let doc = self.document.read(cx);
        let Some(info) = doc.scene().type_info(id).cloned() else {
            return root;
        };
        let context = match doc
            .active_state()
            .and_then(|state| doc.scene().state(state))
        {
            Some(state) => format!("Editing state \"{}\"", state.name),
            None => "Editing base state".to_string(),
        };

        let summary = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(
                div()
                    .text_color(theme::text())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(info.name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(90.))
                            .flex_none()
                            .text_color(theme::text_muted())
                            .child("id"),
                    )
                    .child(div().flex_1().h(px(18.)).child(fields.name.clone())),
            )
            .child(div().text_color(theme::text_muted()).child(context));

        let sections: Vec<_> = info
            .groups()
            .into_iter()
            .map(|group| {
                let rows: Vec<_> = info
                    .props
                    .iter()
                    .filter(|spec| spec.group == group)
                    .map(|spec| self.property_row(id, spec, cx).into_any_element())
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .pb_1()
                    .child(
                        div()
                            .h(theme::ROW_HEIGHT)
                            .px_2()
                            .flex()
                            .items_center()
                            .bg(theme::header_bg())
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(group),
                    )
                    .children(rows)
            })
            .collect();

        root.child(summary)
            .child(
                div()
                    .id("properties-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(sections),
            )
            .when(self.scrub.is_some(), |el| {
                el.child(track_drag(
                    cx.entity(),
                    Self::on_scrub_move,
                    Self::on_scrub_end,
                ))
            })
    }
}
