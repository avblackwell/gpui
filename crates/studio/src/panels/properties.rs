//! Property editor: the properties of the item selected in the navigator.

use gpui::{Context, FontWeight, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use super::panel_header;
use crate::theme;

struct Section {
    title: &'static str,
    rows: Vec<(&'static str, &'static str)>,
}

pub struct Properties {
    item_type: SharedString,
    item_id: SharedString,
    sections: Vec<Section>,
}

impl Properties {
    pub fn new() -> Self {
        Self {
            item_type: "Button".into(),
            item_id: "submitButton".into(),
            sections: vec![
                Section {
                    title: "Geometry - 2D",
                    rows: vec![("X", "180"), ("Y", "164"), ("Width", "120"), ("Height", "32")],
                },
                Section {
                    title: "Visibility",
                    rows: vec![("Visible", "true"), ("Opacity", "1.00"), ("Clip", "false")],
                },
                Section {
                    title: "Button",
                    rows: vec![
                        ("Text", "Submit"),
                        ("Checkable", "false"),
                        ("Enabled", "true"),
                    ],
                },
                Section {
                    title: "Font",
                    rows: vec![("Family", "Open Sans"), ("Size", "14 px"), ("Weight", "Normal")],
                },
            ],
        }
    }
}

fn property_row(label: &'static str, value: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .h(theme::ROW_HEIGHT)
        .px_2()
        .gap_2()
        .text_xs()
        .child(
            div()
                .w(px(90.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(
            div()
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
                .child(value),
        )
}

impl Render for Properties {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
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
                    .child(self.item_type.clone()),
            )
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(format!("id: {}", self.item_id)),
            );

        let sections = self.sections.iter().map(|section| {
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
                        .child(section.title),
                )
                .children(
                    section
                        .rows
                        .iter()
                        .map(|(label, value)| property_row(label, value)),
                )
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header("Properties"))
            .child(summary)
            .child(
                div()
                    .id("properties-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(sections),
            )
    }
}
