//! The root view: toolbar on top, the four panels in the middle, status bar at the bottom.
//!
//! The workspace creates the shared `Document` and `Selection` entities and hands each
//! panel a handle. It handles the editor-wide actions, such as undo and redo.

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Window,
};
use scene::sample;

use crate::actions::{Cancel, DeleteSelection, Redo, Undo};
use crate::commands;
use crate::document::Document;
use crate::panels::{
    canvas::Canvas, navigator::Navigator, properties::Properties, small_button, timeline::Timeline,
};
use crate::selection::Selection;
use crate::theme;

pub struct Workspace {
    document: Entity<Document>,
    focus_handle: FocusHandle,
    navigator: Entity<Navigator>,
    canvas: Entity<Canvas>,
    properties: Entity<Properties>,
    timeline: Entity<Timeline>,
}

impl Workspace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let selection = cx.new(|_| Selection::default());
        let document = cx.new(|_| Document::new(sample::screen01(), selection.clone()));
        Self {
            focus_handle: cx.focus_handle(),
            navigator: cx.new(|cx| Navigator::new(document.clone(), selection.clone(), cx)),
            canvas: cx.new(|cx| Canvas::new(document.clone(), selection.clone(), cx)),
            properties: cx.new(|cx| Properties::new(document.clone(), selection.clone(), cx)),
            timeline: cx.new(|_| Timeline::new()),
            document,
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.undo(cx));
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.redo(cx));
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.cancel_gesture(cx));
    }

    fn delete_selection(&mut self, _: &DeleteSelection, _: &mut Window, cx: &mut Context<Self>) {
        commands::delete_selection(&self.document, cx);
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let can_undo = doc.undo_label().is_some();
        let can_redo = doc.redo_label().is_some();
        let has_selection = doc.selection().read(cx).primary().is_some();

        let add =
            |type_name: &'static str, cx: &mut Context<Self>| {
                small_button(
                    ("add", type_name.as_ptr() as usize),
                    format!("+ {type_name}"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    commands::add_item(&this.document, type_name, cx)
                }))
            };

        // The editing context: base, or one of the document's states.
        let active = doc.active_state();
        let state_chip = |id: &'static str,
                          label: String,
                          state: Option<scene::StateId>,
                          cx: &mut Context<Self>| {
            small_button(
                gpui::SharedString::from(format!("state-{id}-{label}")),
                label,
                true,
            )
            .when(active == state, |chip| chip.bg(theme::selection()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.document
                    .update(cx, |doc, cx| doc.set_active_state(state, cx))
            }))
        };
        let state_list: Vec<_> = doc
            .scene()
            .states()
            .iter()
            .map(|s| (s.id, s.name.clone()))
            .collect();
        let mut states = vec![state_chip("base", "Base".into(), None, cx).into_any_element()];
        for (id, name) in state_list {
            states.push(state_chip("named", name, Some(id), cx).into_any_element());
        }

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(theme::TOOLBAR_HEIGHT)
            .px_2()
            .bg(theme::panel_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(
                small_button("undo", "↶ Undo", can_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(&Undo, window, cx))),
            )
            .child(
                small_button("redo", "↷ Redo", can_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(&Redo, window, cx))),
            )
            .child(div().w(px(12.)))
            .child(add("Rectangle", cx))
            .child(add("Text", cx))
            .child(add("Image", cx))
            .child(small_button("delete", "Delete", has_selection).on_click(
                cx.listener(|this, _, _, cx| commands::delete_selection(&this.document, cx)),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("State"),
            )
            .children(states)
    }

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let doc = self.document.read(cx);
        let (text, bg) = match (doc.last_error(), doc.undo_label()) {
            (Some(error), _) => (error.to_string(), gpui::red()),
            (None, Some(label)) => (format!("Ready  ·  Undo: {label}"), theme::accent()),
            (None, None) => ("Ready".to_string(), theme::accent()),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(theme::STATUS_BAR_HEIGHT)
            .px_2()
            .bg(bg)
            .text_xs()
            .text_color(gpui::white())
            .child(text)
            .child(format!(
                "{} items  ·  revision {}",
                doc.scene().item_count(),
                doc.scene().revision()
            ))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().flex_1().min_h_0().child(self.canvas.clone()))
            .child(
                div()
                    .h(theme::TIMELINE_HEIGHT)
                    .flex_none()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(self.timeline.clone()),
            );

        let main = div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .w(theme::NAVIGATOR_WIDTH)
                    .flex_none()
                    .border_r_1()
                    .border_color(theme::border())
                    .child(self.navigator.clone()),
            )
            .child(center)
            .child(
                div()
                    .w(theme::PROPERTIES_WIDTH)
                    .flex_none()
                    .border_l_1()
                    .border_color(theme::border())
                    .child(self.properties.clone()),
            );

        div()
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::delete_selection))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::app_bg())
            .child(self.toolbar(cx))
            .child(main)
            .child(self.status_bar(cx))
    }
}
