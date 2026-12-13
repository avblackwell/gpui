//! Welcome mode: create or open a project, reopen a recent one, or start from an example.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, Entity, FontWeight, IntoElement, Render, Window};

use crate::actions::{NewFileFromTemplate, NewProject, OpenFile, ShowDesign};
use crate::document::Document;
use crate::files;
use crate::panels::small_button;
use crate::recent::{self, RecentProjects};
use crate::theme;

/// An example: its name, a line about it, and the scene it opens.
type Example = (&'static str, &'static str, fn() -> scene::SceneDocument);

/// The examples Welcome offers.
fn examples() -> [Example; 2] {
    [
        (
            "Login screen",
            "A header, a name field and a button, with a pressed state.",
            scene::sample::screen01,
        ),
        (
            "Blank screen",
            "One 640 × 480 rectangle to start from.",
            files::blank_scene,
        ),
    ]
}

pub struct Welcome {
    document: Entity<Document>,
    recent: Entity<RecentProjects>,
}

impl Welcome {
    pub fn new(
        document: Entity<Document>,
        recent: Entity<RecentProjects>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&recent, |_, _, cx| cx.notify()).detach();
        Self { document, recent }
    }

    fn open_recent(&mut self, entry: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !entry.exists() {
            self.recent.update(cx, |recent, cx| {
                recent.remove(&entry);
                cx.notify();
            });
            let message = format!("{} no longer exists", entry.display());
            self.document
                .update(cx, |doc, cx| doc.report_error(message, cx));
            return;
        }
        files::open_path(self.document.clone(), entry, cx).detach();
        window.dispatch_action(Box::new(ShowDesign), cx);
    }
}

fn heading(text: &'static str) -> gpui::Div {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(text)
}

fn card(
    id: impl Into<gpui::ElementId>,
    title: String,
    detail: String,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(theme::border())
        .bg(theme::panel_bg())
        .cursor_pointer()
        .hover(|s| s.border_color(theme::accent()))
        .child(div().text_color(theme::text()).child(title))
        .child(
            div()
                .text_color(theme::text_muted())
                .overflow_hidden()
                .whitespace_nowrap()
                .child(detail),
        )
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let action_button =
            |id: &'static str, label: &'static str| small_button(id, label, true).py_1().w_full();
        let sidebar =
            div()
                .flex()
                .flex_col()
                .gap_2()
                .w(px(200.))
                .flex_none()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child("Design Studio"),
                )
                .child(
                    action_button("welcome-new-project", "Create Project…").on_click(cx.listener(
                        |_, _, window, cx| window.dispatch_action(Box::new(NewProject), cx),
                    )),
                )
                .child(
                    action_button("welcome-open", "Open Project or File…").on_click(cx.listener(
                        |_, _, window, cx| {
                            window.dispatch_action(Box::new(OpenFile), cx);
                        },
                    )),
                )
                .child(
                    action_button("welcome-new-file", "New File…").on_click(cx.listener(
                        |_, _, window, cx| {
                            window.dispatch_action(Box::new(NewFileFromTemplate), cx)
                        },
                    )),
                )
                .child(
                    action_button("welcome-design", "Go to Design (Ctrl+2)").on_click(cx.listener(
                        |_, _, window, cx| window.dispatch_action(Box::new(ShowDesign), cx),
                    )),
                );

        let entries = self.recent.read(cx).entries().to_vec();
        let recent_list: Vec<_> = if entries.is_empty() {
            vec![div()
                .text_color(theme::text_muted())
                .child("Projects you create or open show up here.")
                .into_any_element()]
        } else {
            entries
                .into_iter()
                .enumerate()
                .map(|(ix, entry)| {
                    let (name, folder) = recent::describe(&entry);
                    card(("welcome-recent", ix), name, folder)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_recent(entry.clone(), window, cx)
                        }))
                        .into_any_element()
                })
                .collect()
        };
        let example_cards: Vec<_> = examples()
            .into_iter()
            .enumerate()
            .map(|(ix, (name, detail, make))| {
                card(
                    ("welcome-example", ix),
                    name.to_string(),
                    detail.to_string(),
                )
                .w(px(320.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.document
                        .update(cx, |doc, cx| doc.open_scene(make(), None, cx));
                    window.dispatch_action(Box::new(ShowDesign), cx);
                }))
                .into_any_element()
            })
            .collect();

        div()
            .id("welcome")
            .size_full()
            .flex()
            .gap_6()
            .p_6()
            .bg(theme::app_bg())
            .text_xs()
            .overflow_y_scroll()
            .child(sidebar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap_3()
                    .child(heading("Recent Projects"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .max_w(px(640.))
                            .children(recent_list),
                    )
                    .child(heading("Examples"))
                    .child(div().flex().flex_wrap().gap_2().children(example_cards)),
            )
    }
}
