//! The four docked panels of the editor, plus a shared header helper.

pub mod canvas;
pub mod navigator;
pub mod properties;
pub mod timeline;

use gpui::{Div, FontWeight, SharedString, div, prelude::*};

use crate::theme;

/// The title strip at the top of each panel.
pub fn panel_header(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(theme::PANEL_HEADER_HEIGHT)
        .px_2()
        .bg(theme::header_bg())
        .border_b_1()
        .border_color(theme::border())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(title.into())
}
