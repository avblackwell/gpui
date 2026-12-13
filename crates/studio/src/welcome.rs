//! Welcome mode: create or open a project, reopen a recent one, start from an example,
//! follow a tutorial, read the Qt news, or take the UI tour.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, Entity, FontWeight, IntoElement, Render, Window};

use crate::actions::{NewFileFromTemplate, NewProject, OpenFile, ShowDesign, StartUiTour};
use crate::document::Document;
use crate::files;
use crate::news::{self, NewsItem};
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

/// The news shown, and whether it is being fetched or could not be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct News {
    pub items: Vec<NewsItem>,
    pub loading: bool,
    pub error: Option<String>,
}

pub struct Welcome {
    document: Entity<Document>,
    recent: Entity<RecentProjects>,
    news: News,
}

impl Welcome {
    pub fn new(
        document: Entity<Document>,
        recent: Entity<RecentProjects>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&recent, |_, _, cx| cx.notify()).detach();
        let mut welcome = Self {
            document,
            recent,
            news: News::default(),
        };
        if !cfg!(test) {
            welcome.load_news(cx);
        }
        welcome
    }

    #[cfg(test)]
    pub fn news(&self) -> &News {
        &self.news
    }

    /// Shows the kept news, and fetches the feed again when it is a day old.
    fn load_news(&mut self, cx: &mut Context<Self>) {
        let Some(path) = news::cache_path() else {
            return;
        };
        let (items, fresh) = news::load_cache(&path);
        self.news.items = items;
        if fresh {
            return;
        }
        self.news.loading = true;
        let fetch = cx.background_executor().spawn(async move {
            let result = news::fetch();
            if let Ok(items) = &result {
                news::save_cache(&path, items);
            }
            result
        });
        cx.spawn(async move |this, cx| {
            let result = fetch.await;
            this.update(cx, |this, cx| this.set_news(result, cx)).ok();
        })
        .detach();
    }

    /// Shows fetched news, or why there is none.
    pub fn set_news(&mut self, result: Result<Vec<NewsItem>, String>, cx: &mut Context<Self>) {
        self.news.loading = false;
        match result {
            Ok(items) => {
                self.news.items = items;
                self.news.error = None;
            }
            Err(error) => self.news.error = Some(error),
        }
        cx.notify();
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
                .text_ellipsis()
                .child(detail),
        )
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let action_button =
            |id: &'static str, label: &'static str| small_button(id, label, true).py_1().w_full();
        let sidebar = div()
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
                action_button("welcome-new-project", "Create Project…").on_click(
                    cx.listener(|_, _, window, cx| {
                        window.dispatch_action(Box::new(NewProject), cx)
                    }),
                ),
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
                    |_, _, window, cx| window.dispatch_action(Box::new(NewFileFromTemplate), cx),
                )),
            )
            .child(
                action_button("welcome-design", "Go to Design (Ctrl+2)").on_click(
                    cx.listener(|_, _, window, cx| {
                        window.dispatch_action(Box::new(ShowDesign), cx)
                    }),
                ),
            )
            .child(action_button("welcome-tour", "Take UI Tour").on_click(
                cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(StartUiTour), cx)),
            ));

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

        let tutorial_cards: Vec<_> = news::TUTORIALS
            .iter()
            .enumerate()
            .map(|(ix, tutorial)| {
                let url = tutorial.url;
                card(
                    ("welcome-tutorial", ix),
                    tutorial.title.to_string(),
                    tutorial.detail.to_string(),
                )
                .w(px(260.))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
                .into_any_element()
            })
            .collect();
        let news = &self.news;
        let mut news_rows: Vec<gpui::AnyElement> = news
            .items
            .iter()
            .take(6)
            .enumerate()
            .map(|(ix, item)| {
                let link = item.link.clone();
                div()
                    .id(("welcome-news", ix))
                    .flex()
                    .gap_2()
                    .py_0p5()
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::accent()))
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .text_color(theme::text_muted())
                            .child(item.short_date()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(item.title.clone()),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&link)))
                    .into_any_element()
            })
            .collect();
        if news_rows.is_empty() {
            let note = if news.loading {
                "Fetching the Qt blog…".to_string()
            } else if let Some(error) = &news.error {
                format!("The Qt blog could not be reached: {error}")
            } else {
                "No news yet.".to_string()
            };
            news_rows.push(
                div()
                    .text_color(theme::text_muted())
                    .child(note)
                    .into_any_element(),
            );
        }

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
                    .child(div().flex().flex_wrap().gap_2().children(example_cards))
                    .child(heading("Tutorials"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .max_w(px(820.))
                            .children(tutorial_cards),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(320.))
                    .flex_none()
                    .child(heading("News"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .text_color(theme::text())
                            .children(news_rows),
                    ),
            )
    }
}
