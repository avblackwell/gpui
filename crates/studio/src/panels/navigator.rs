//! Navigator: the tree of items in the current QML document.

use gpui::{Context, IntoElement, Render, SharedString, Window, div, prelude::*, px};

use super::panel_header;
use crate::theme;

struct Node {
    name: SharedString,
    kind: SharedString,
    depth: usize,
}

pub struct Navigator {
    nodes: Vec<Node>,
    selected: usize,
}

impl Navigator {
    pub fn new() -> Self {
        let node = |depth, name: &str, kind: &str| Node {
            name: name.to_string().into(),
            kind: kind.to_string().into(),
            depth,
        };
        Self {
            nodes: vec![
                node(0, "Screen01", "Rectangle"),
                node(1, "background", "Image"),
                node(1, "header", "Row"),
                node(2, "logo", "Image"),
                node(2, "title", "Text"),
                node(1, "content", "Column"),
                node(2, "nameField", "TextField"),
                node(2, "submitButton", "Button"),
                node(1, "footer", "Text"),
            ],
            selected: 7,
        }
    }
}

impl Render for Navigator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.nodes.iter().enumerate().map(|(ix, node)| {
            let selected = ix == self.selected;
            div()
                .id(("navigator-row", ix))
                .flex()
                .items_center()
                .gap_2()
                .h(theme::ROW_HEIGHT)
                .pl(px(8. + 14. * node.depth as f32))
                .pr_2()
                .text_xs()
                .when(selected, |row| row.bg(theme::selection()))
                .hover(|row| row.bg(theme::header_bg()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected = ix;
                    cx.notify();
                }))
                .child(div().size(px(8.)).rounded_sm().bg(theme::accent()))
                .child(div().text_color(theme::text()).child(node.name.clone()))
                .child(div().text_color(theme::text_muted()).child(node.kind.clone()))
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(panel_header("Navigator"))
            .child(
                div()
                    .id("navigator-tree")
                    .flex_1()
                    .overflow_y_scroll()
                    .py_1()
                    .children(rows),
            )
    }
}
