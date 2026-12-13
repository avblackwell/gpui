//! Navigator: the tree of items in the document. Dropping a component from the library
//! onto a row adds it inside that item if it is a container, else right after it; dropping
//! below the rows adds it to the root.

use gpui::{
    div, prelude::*, px, uniform_list, Context, Entity, FocusHandle, IntoElement, MouseButton,
    Render, Subscription, Window,
};
use scene::ItemId;

use super::assets::AssetDrag;
use super::components::DraggedComponent;
use super::{panel_header, small_button};
use crate::commands;
use crate::document::{DocEvent, Document};
use crate::selection::Selection;
use crate::theme;

pub struct Navigator {
    document: Entity<Document>,
    selection: Entity<Selection>,
    /// The tree flattened to `(item, depth)` rows, rebuilt only when the structure changes.
    rows: Vec<(ItemId, usize)>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl Navigator {
    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&document, |this, document, event: &DocEvent, cx| {
            let DocEvent::Changed {
                structure_changed, ..
            } = event;
            if *structure_changed {
                this.rows = document.read(cx).scene().flatten();
            }
        });
        let rows = document.read(cx).scene().flatten();
        Self {
            document,
            selection,
            rows,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement> {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let selection = self.selection.read(cx);
        self.rows[range.clone()]
            .iter()
            .zip(range)
            .filter_map(|(&(id, depth), ix)| {
                let item = scene.item(id)?;
                let selected = selection.contains(id);
                let visible = doc
                    .resolve(id, "visible")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                Some(
                    div()
                        .id(("navigator-row", ix))
                        .debug_selector(|| format!("navigator-{}", item.name))
                        .flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .h(theme::ROW_HEIGHT)
                        .pl(px(8. + 14. * depth as f32))
                        .pr_2()
                        .text_xs()
                        .when(selected, |row| row.bg(theme::selection()))
                        .when(!selected, |row| row.hover(|row| row.bg(theme::header_bg())))
                        .drag_over::<DraggedComponent>(|row, _, _, _| {
                            row.bg(theme::selection())
                                .border_1()
                                .border_color(theme::accent())
                        })
                        .on_drop(cx.listener(move |this, dragged: &DraggedComponent, _, cx| {
                            commands::drop_on_item(&this.document, dragged.type_name, id, cx);
                        }))
                        .drag_over::<AssetDrag>(|row, _, _, _| row.bg(theme::selection()))
                        .on_drop(cx.listener(move |this, drag: &AssetDrag, _, cx| {
                            commands::add_asset_item(&this.document, &drag.0, Some(id), None, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                let toggle = event.modifiers.shift || event.modifiers.secondary(cx);
                                this.selection.update(cx, |selection, cx| {
                                    if toggle {
                                        selection.toggle(id, cx)
                                    } else {
                                        selection.select(id, cx)
                                    }
                                });
                            }),
                        )
                        .child(div().size(px(8.)).rounded_sm().bg(theme::accent()))
                        .child(
                            div()
                                .text_color(if visible {
                                    theme::text()
                                } else {
                                    theme::text_muted()
                                })
                                .child(item.name.clone()),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(item.type_name.clone()),
                        ),
                )
            })
            .collect()
    }
}

impl Render for Navigator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_selection = self.selection.read(cx).primary().is_some();
        let header = panel_header("Navigator").justify_between().child(
            div()
                .flex()
                .gap_1()
                .child(
                    small_button("navigator-up", "↑", has_selection).on_click(cx.listener(
                        |this, _, _, cx| commands::reorder_selection(&this.document, -1, cx),
                    )),
                )
                .child(
                    small_button("navigator-down", "↓", has_selection).on_click(cx.listener(
                        |this, _, _, cx| commands::reorder_selection(&this.document, 1, cx),
                    )),
                ),
        );

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .track_focus(&self.focus_handle)
            .child(header)
            .child(
                uniform_list(
                    "navigator-tree",
                    self.rows.len(),
                    cx.processor(Self::render_rows),
                )
                .flex_1()
                .py_1(),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedComponent, _, cx| {
                let root = this.document.read(cx).scene().root();
                commands::drop_on_item(&this.document, dragged.type_name, root, cx);
            }))
    }
}
