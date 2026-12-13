//! The Output view: the application output log. Lines the live preview prints, with its
//! errors in red, and the editor's own messages.

use gpui::{div, prelude::*, px, Context, Entity, IntoElement, Render, ScrollHandle, Window};

use super::small_button;
use crate::output::{OutputLog, Source};
use crate::theme;

pub struct OutputView {
    log: Entity<OutputLog>,
    scroll: ScrollHandle,
    /// Only the preview's lines.
    preview_only: bool,
}

impl OutputView {
    pub fn new(log: Entity<OutputLog>, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        cx.observe(&log, {
            let scroll = scroll.clone();
            move |_, _, cx| {
                // New lines keep the view at the bottom.
                scroll.scroll_to_bottom();
                cx.notify();
            }
        })
        .detach();
        Self {
            log,
            scroll,
            preview_only: false,
        }
    }
}

impl Render for OutputView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(
                small_button("output-preview-only", "Preview only", true)
                    .when(self.preview_only, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.preview_only = !this.preview_only;
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(small_button("output-clear", "Clear", true).on_click(
                cx.listener(|this, _, _, cx| this.log.update(cx, |log, cx| log.clear(cx))),
            ));
        let log = self.log.read(cx);
        let mut list = div()
            .id("output-lines")
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_2()
            .py_1()
            .overflow_y_scroll()
            .font_family("monospace");
        let mut any = false;
        for line in log.lines() {
            if self.preview_only && line.source != Source::Preview {
                continue;
            }
            any = true;
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .min_h(px(16.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.))
                            .text_color(theme::text_muted())
                            .child(match line.source {
                                Source::Preview => "preview",
                                Source::Editor => "editor",
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .when(line.error, |d| d.text_color(gpui::red()))
                            .child(line.text.clone()),
                    ),
            );
        }
        if !any {
            list = list.child(
                div()
                    .text_color(theme::text_muted())
                    .child("Nothing yet. Start the live preview to see what the app prints."),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .text_xs()
            .text_color(theme::text())
            .child(toolbar)
            .child(list)
    }
}
