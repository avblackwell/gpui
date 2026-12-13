//! Timeline: keyframe tracks for animated properties.

use gpui::{Context, IntoElement, Render, Window, div, prelude::*, px};

use super::panel_header;
use crate::theme;

const LABEL_WIDTH: f32 = 180.;
const FRAME_COUNT: usize = 100;
const FRAME_WIDTH: f32 = 6.;

struct Track {
    name: &'static str,
    keyframes: Vec<usize>,
}

pub struct Timeline {
    tracks: Vec<Track>,
    playhead: usize,
}

impl Timeline {
    pub fn new() -> Self {
        Self {
            tracks: vec![
                Track { name: "header · opacity", keyframes: vec![0, 20] },
                Track { name: "title · x", keyframes: vec![10, 35, 60] },
                Track { name: "submitButton · scale", keyframes: vec![40, 55, 70] },
                Track { name: "footer · y", keyframes: vec![70, 100] },
            ],
            playhead: 25,
        }
    }
}

fn frame_x(frame: usize) -> f32 {
    frame as f32 * FRAME_WIDTH
}

impl Render for Timeline {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ruler = div()
            .flex()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(div().w(px(LABEL_WIDTH)).flex_none())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .overflow_hidden()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .children((0..=FRAME_COUNT).step_by(10).map(|frame| {
                        div()
                            .absolute()
                            .left(px(frame_x(frame) + 4.))
                            .top(px(3.))
                            .pl_1()
                            .border_l_1()
                            .border_color(theme::text_muted())
                            .child(frame.to_string())
                    })),
            );

        let playhead = self.playhead;
        let tracks = self.tracks.iter().map(|track| {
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
                        .px_2()
                        .text_xs()
                        .text_color(theme::text())
                        .child(track.name),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .overflow_hidden()
                        .children(track.keyframes.iter().map(|&frame| {
                            div()
                                .absolute()
                                .left(px(frame_x(frame)))
                                .top(px(7.))
                                .size(px(8.))
                                .rounded_sm()
                                .bg(theme::accent())
                        }))
                        .child(
                            div()
                                .absolute()
                                .left(px(frame_x(playhead) + 4.))
                                .top_0()
                                .bottom_0()
                                .w(px(1.))
                                .bg(gpui::red()),
                        ),
                )
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header(format!(
                "Timeline  ·  frame {} / {}",
                self.playhead, FRAME_COUNT
            )))
            .child(ruler)
            .child(
                div()
                    .id("timeline-tracks")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(tracks),
            )
    }
}
