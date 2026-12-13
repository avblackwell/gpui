//! The root view: toolbar on top, the four panels in the middle, status bar at the bottom.

use gpui::{AppContext, Context, Entity, IntoElement, Render, Window, div, prelude::*, px};

use crate::panels::{
    canvas::Canvas, navigator::Navigator, properties::Properties, timeline::Timeline,
};
use crate::theme;

pub struct Workspace {
    navigator: Entity<Navigator>,
    canvas: Entity<Canvas>,
    properties: Entity<Properties>,
    timeline: Entity<Timeline>,
}

impl Workspace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            navigator: cx.new(|_| Navigator::new()),
            canvas: cx.new(|_| Canvas::new()),
            properties: cx.new(|_| Properties::new()),
            timeline: cx.new(|_| Timeline::new()),
        }
    }
}

fn toolbar() -> impl IntoElement {
    let button = |label: &'static str| {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .text_xs()
            .text_color(theme::text())
            .bg(theme::header_bg())
            .child(label)
    };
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
        .child(button("◀"))
        .child(button("▶"))
        .child(div().w(px(12.)))
        .child(button("Screen01.ui.qml"))
        .child(div().flex_1())
        .child(button("Design"))
        .child(button("Code"))
        .child(button("Run"))
}

fn status_bar() -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(theme::STATUS_BAR_HEIGHT)
        .px_2()
        .bg(theme::accent())
        .text_xs()
        .text_color(gpui::white())
        .child("Ready")
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::app_bg())
            .child(toolbar())
            .child(main)
            .child(status_bar())
    }
}
