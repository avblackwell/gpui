//! 2D canvas: the design surface where the selected screen is drawn.

use gpui::{Context, IntoElement, Render, Window, div, prelude::*, px, rgb};

use super::panel_header;
use crate::theme;

pub struct Canvas;

impl Canvas {
    pub fn new() -> Self {
        Self
    }
}

impl Render for Canvas {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // A placeholder "Screen01" mock-up, roughly the shape of the navigator tree.
        let screen = div()
            .flex()
            .flex_col()
            .w(px(480.))
            .h(px(320.))
            .bg(rgb(0xeaeaea))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(48.))
                    .px_4()
                    .bg(rgb(0x41cd52))
                    .child(div().size(px(24.)).rounded_full().bg(rgb(0xffffff)))
                    .child(div().text_color(rgb(0xffffff)).child("My Application")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(240.))
                            .h(px(32.))
                            .px_2()
                            .flex()
                            .items_center()
                            .bg(rgb(0xffffff))
                            .border_1()
                            .border_color(rgb(0xb0b0b0))
                            .text_sm()
                            .text_color(rgb(0x909090))
                            .child("Enter your name"),
                    )
                    .child(
                        div()
                            .w(px(120.))
                            .h(px(32.))
                            .flex()
                            .justify_center()
                            .items_center()
                            .bg(rgb(0x2d9cdb))
                            .border_2()
                            .border_color(theme::accent())
                            .text_sm()
                            .text_color(rgb(0xffffff))
                            .child("Submit"),
                    ),
            )
            .child(
                div()
                    .h(px(28.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(0x707070))
                    .child("footer"),
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header("2D  ·  Screen01.ui.qml  ·  100%"))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .bg(theme::canvas_bg())
                    .child(screen),
            )
    }
}
