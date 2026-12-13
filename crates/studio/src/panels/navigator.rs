//! Navigator: the tree of items in the document, with the tools to arrange it: move items
//! in and out of parents (arrows, or drag a row onto another), arrange their order, hide
//! them on the canvas, lock them, isolate the selection and export items as aliases.
//! Dropping a component from the library onto a row adds it inside that item if it is a
//! container, else right after it; dropping below the rows adds it to the root.

use gpui::{
    anchored, deferred, div, prelude::*, px, uniform_list, Context, Entity, FocusHandle, Hsla,
    IntoElement, MouseButton, Pixels, Point, Render, SharedString, Subscription, Window,
};
use scene::ItemId;

use super::assets::AssetDrag;
use super::components::DraggedComponent;
use super::{panel_header, small_button};
use crate::actions::{
    EditAnnotation, EditFileAnnotation, EditListModel, IsolateSelection, JumpToCode, ShowAll,
};
use crate::commands;
use crate::document::{DocEvent, Document};
use crate::navigator_commands::{self as nav, Arrange, Flag};
use crate::selection::Selection;
use crate::theme;

/// Rows being dragged onto another row.
#[derive(Clone)]
pub struct RowDrag(pub Vec<ItemId>);

pub struct RowDragPreview(SharedString);

impl Render for RowDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(theme::selection())
            .text_xs()
            .text_color(theme::text())
            .child(self.0.clone())
    }
}

pub struct Navigator {
    document: Entity<Document>,
    selection: Entity<Selection>,
    /// The tree flattened to `(item, depth)` rows, rebuilt only when the structure changes.
    rows: Vec<(ItemId, usize)>,
    /// Colour each item's icon by its kind.
    colorize: bool,
    /// The open context or Arrange menu, at a place in the panel.
    menu: Option<Point<Pixels>>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

/// The icon colour for a type, by kind: shapes, text, images, layouts and controls.
fn kind_color(type_name: &str) -> Hsla {
    use gpui::hsla;
    match type_name {
        "Rectangle" => hsla(0.58, 0.6, 0.6, 1.),
        "Text" | "TextField" => hsla(0.13, 0.7, 0.6, 1.),
        "Image" => hsla(0.33, 0.5, 0.55, 1.),
        "Row" | "Column" | "Grid" | "Flow" => hsla(0.75, 0.45, 0.65, 1.),
        "Button" | "MouseArea" => hsla(0.03, 0.7, 0.62, 1.),
        _ => hsla(0., 0., 0.6, 1.),
    }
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
            colorize: true,
            menu: None,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    fn icon_button(
        id: SharedString,
        glyph: &'static str,
        on: bool,
        tooltip_on: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w(px(16.))
            .flex()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .text_color(if on {
                theme::text()
            } else {
                theme::text_muted()
            })
            .when(!tooltip_on, |d| d.opacity(0.35))
            .hover(|s| s.bg(theme::selection()).opacity(1.))
            .child(glyph)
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
        let selected_ids = selection.items().to_vec();
        let colorize = self.colorize;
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
                let flags = item.editor;
                let locked_by_parent = !flags.locked && doc.is_locked(id);
                let exported = nav::alias_of(scene, id).is_some();
                let annotated = item.annotation.as_ref().map(|a| a.comments.len());
                let is_root = id == scene.root();
                // Dragging a selected row drags the whole selection.
                let drag_ids = if selected {
                    selected_ids.clone()
                } else {
                    vec![id]
                };
                let drag_label: SharedString = if drag_ids.len() > 1 {
                    format!("{} items", drag_ids.len()).into()
                } else {
                    item.name.clone().into()
                };
                let dot_color = if colorize {
                    kind_color(&item.type_name)
                } else {
                    theme::accent()
                };
                Some(
                    div()
                        .id(("navigator-row", ix))
                        .debug_selector(|| format!("navigator-{}", item.name))
                        .group("navigator-row")
                        .flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .h(theme::ROW_HEIGHT)
                        .pl(px(8. + 14. * depth as f32))
                        .pr_1()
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
                        .when(!is_root, |row| {
                            row.on_drag(RowDrag(drag_ids), move |_, _, _, cx| {
                                let label = drag_label.clone();
                                cx.new(|_| RowDragPreview(label))
                            })
                        })
                        .drag_over::<RowDrag>(|row, _, _, _| {
                            row.border_1().border_color(theme::accent())
                        })
                        .on_drop(cx.listener(move |this, drag: &RowDrag, _, cx| {
                            nav::move_into(&this.document, drag.0.clone(), id, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.menu = None;
                                let toggle = event.modifiers.shift || event.modifiers.secondary(cx);
                                this.selection.update(cx, |selection, cx| {
                                    if toggle {
                                        selection.toggle(id, cx)
                                    } else if !selection.contains(id) {
                                        selection.select(id, cx)
                                    }
                                });
                            }),
                        )
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            // A plain click on one of several selected rows selects it alone,
                            // once it is clear no drag started.
                            let m = event.modifiers();
                            if !(m.shift || m.secondary(cx)) {
                                this.selection.update(cx, |s, cx| s.select(id, cx));
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                if !this.selection.read(cx).contains(id) {
                                    this.selection.update(cx, |s, cx| s.select(id, cx));
                                }
                                this.menu = Some(event.position);
                                cx.notify();
                            }),
                        )
                        .child(div().size(px(8.)).rounded_sm().bg(dot_color))
                        .child(
                            div()
                                .text_color(if visible && !flags.hidden {
                                    theme::text()
                                } else {
                                    theme::text_muted()
                                })
                                .whitespace_nowrap()
                                .child(item.name.clone()),
                        )
                        .when_some(annotated, |row, count| {
                            // Annotated items show their comment count.
                            row.child(
                                div()
                                    .id(("nav-annotated", ix))
                                    .px_1()
                                    .rounded_sm()
                                    .bg(theme::inherited())
                                    .text_color(gpui::black())
                                    .cursor_pointer()
                                    .child(format!("✎{count}"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.selection.update(cx, |s, cx| s.select(id, cx));
                                        window.dispatch_action(Box::new(EditAnnotation), cx);
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(theme::text_muted())
                                .child(item.type_name.clone()),
                        )
                        .when(!is_root, |row| {
                            row.child(
                                Self::icon_button(
                                    SharedString::from(format!("nav-alias-{ix}")),
                                    "⇄",
                                    exported,
                                    exported,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        nav::toggle_alias(&this.document, id, cx)
                                    },
                                )),
                            )
                        })
                        .child(
                            Self::icon_button(
                                SharedString::from(format!("nav-eye-{ix}")),
                                if flags.hidden { "○" } else { "◉" },
                                !flags.hidden,
                                flags.hidden,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    nav::toggle_flag(&this.document, id, Flag::Hidden, cx)
                                },
                            )),
                        )
                        .child(
                            Self::icon_button(
                                SharedString::from(format!("nav-lock-{ix}")),
                                if flags.locked || locked_by_parent {
                                    "▣"
                                } else {
                                    "□"
                                },
                                flags.locked,
                                flags.locked || locked_by_parent,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    nav::toggle_flag(&this.document, id, Flag::Locked, cx)
                                },
                            )),
                        ),
                )
            })
            .collect()
    }

    fn menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let primary = doc.selection().read(cx).primary();
        let has = primary.is_some_and(|id| id != doc.scene().root());
        let isolated = doc.isolated().is_some();
        let has_model = primary
            .is_some_and(|id| crate::list_model_editor::model_target(doc.scene(), id).is_some());
        let exported = primary
            .and_then(|id| nav::alias_of(doc.scene(), id))
            .is_some();
        let flags = primary
            .and_then(|id| doc.scene().item(id))
            .map(|i| i.editor)
            .unwrap_or_default();
        let is_instance = crate::component_commands::component_file(&self.document, cx).is_some();
        let row = |id: &'static str, label: String, enabled: bool| {
            div()
                .id(id)
                .px_3()
                .h(px(22.))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when(enabled, |r| {
                    r.cursor_pointer().hover(|s| s.bg(theme::selection()))
                })
                .when(!enabled, |r| r.text_color(theme::text_muted()))
                .child(label)
        };
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.menu = None;
            cx.notify();
        };
        let mut menu = div()
            .id("navigator-menu")
            .min_w(px(190.))
            .py_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| close(this, cx)));
        for (i, how) in Arrange::ALL.into_iter().enumerate() {
            let ids = ["arr-0", "arr-1", "arr-2", "arr-3", "arr-4"];
            menu = menu.child(row(ids[i], how.label().into(), has).on_click(cx.listener(
                move |this, _, _, cx| {
                    nav::arrange(&this.document, how, cx);
                    close(this, cx);
                },
            )));
        }
        menu.child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                row("nav-out", "Move Out of Parent".into(), has).on_click(cx.listener(
                    move |this, _, _, cx| {
                        nav::move_out(&this.document, cx);
                        close(this, cx);
                    },
                )),
            )
            .child(
                row("nav-in", "Move Into Item Above".into(), has).on_click(cx.listener(
                    move |this, _, _, cx| {
                        nav::move_in(&this.document, cx);
                        close(this, cx);
                    },
                )),
            )
            .child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                row("nav-create-component", "Create Component".into(), has).on_click(cx.listener(
                    move |this, _, _, cx| {
                        crate::component_commands::create_component(&this.document, cx);
                        close(this, cx);
                    },
                )),
            )
            .child(
                row("nav-go-into", "Go into Component  F2".into(), is_instance).on_click(
                    cx.listener(move |this, _, _, cx| {
                        crate::component_commands::go_into_component(&this.document, cx).detach();
                        close(this, cx);
                    }),
                ),
            )
            .child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                row(
                    "nav-isolate",
                    "Isolate Selection  Shift+B".into(),
                    primary.is_some(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.dispatch_action(Box::new(IsolateSelection), cx);
                    close(this, cx);
                })),
            )
            .child(
                row("nav-show-all", "Show All  Alt+B".into(), isolated).on_click(cx.listener(
                    move |this, _, window, cx| {
                        window.dispatch_action(Box::new(ShowAll), cx);
                        close(this, cx);
                    },
                )),
            )
            .child(
                row(
                    "nav-hide",
                    if flags.hidden {
                        "Show in Editor"
                    } else {
                        "Hide in Editor"
                    }
                    .into(),
                    primary.is_some(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = primary {
                        nav::toggle_flag(&this.document, id, Flag::Hidden, cx);
                    }
                    close(this, cx);
                })),
            )
            .child(
                row(
                    "nav-lock",
                    if flags.locked { "Unlock" } else { "Lock" }.into(),
                    primary.is_some(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = primary {
                        nav::toggle_flag(&this.document, id, Flag::Locked, cx);
                    }
                    close(this, cx);
                })),
            )
            .child(
                row(
                    "nav-alias",
                    if exported {
                        "Stop Exporting Alias"
                    } else {
                        "Export as Alias"
                    }
                    .into(),
                    has,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(id) = primary {
                        nav::toggle_alias(&this.document, id, cx);
                    }
                    close(this, cx);
                })),
            )
            .child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                row(
                    "nav-annotation",
                    "Edit Annotation...".into(),
                    primary.is_some(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.dispatch_action(Box::new(EditAnnotation), cx);
                    close(this, cx);
                })),
            )
            .child(
                row("nav-list-model", "Edit List Model...".into(), has_model).on_click(
                    cx.listener(move |this, _, window, cx| {
                        window.dispatch_action(Box::new(EditListModel), cx);
                        close(this, cx);
                    }),
                ),
            )
            .child(
                row(
                    "nav-file-annotation",
                    "Edit File Annotation...".into(),
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.dispatch_action(Box::new(EditFileAnnotation), cx);
                    close(this, cx);
                })),
            )
            .child(div().my_1().h(px(1.)).bg(theme::border()))
            .child(
                row("nav-code", "Jump to Code  F4".into(), primary.is_some()).on_click(
                    cx.listener(move |this, _, window, cx| {
                        window.dispatch_action(Box::new(JumpToCode), cx);
                        close(this, cx);
                    }),
                ),
            )
    }
}

impl Render for Navigator {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_selection = self.selection.read(cx).primary().is_some();
        let isolated = self.document.read(cx).isolated().is_some();
        let colorize = self.colorize;
        let header =
            panel_header("")
                .justify_between()
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            small_button("navigator-color", "Color", true)
                                .when(colorize, |b| b.bg(theme::selection()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.colorize = !this.colorize;
                                    cx.notify();
                                })),
                        )
                        .when(isolated, |d| {
                            d.child(
                                small_button("navigator-show-all", "Show all", true).on_click(
                                    cx.listener(|this, _, _, cx| nav::show_all(&this.document, cx)),
                                ),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(small_button("navigator-out", "←", has_selection).on_click(
                            cx.listener(|this, _, _, cx| nav::move_out(&this.document, cx)),
                        ))
                        .child(small_button("navigator-in", "→", has_selection).on_click(
                            cx.listener(|this, _, _, cx| nav::move_in(&this.document, cx)),
                        ))
                        .child(small_button("navigator-up", "↑", has_selection).on_click(
                            cx.listener(|this, _, _, cx| {
                                commands::reorder_selection(&this.document, -1, cx)
                            }),
                        ))
                        .child(small_button("navigator-down", "↓", has_selection).on_click(
                            cx.listener(|this, _, _, cx| {
                                commands::reorder_selection(&this.document, 1, cx)
                            }),
                        ))
                        .child(
                            small_button("navigator-arrange", "⋯", has_selection).on_click(
                                cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                                    let p = event.position();
                                    this.menu = Some(p);
                                    cx.notify();
                                }),
                            ),
                        ),
                );

        let menu = self.menu.map(|at| {
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window()
                    .child(self.menu(cx)),
            )
            .with_priority(2)
        });
        div()
            .key_context("Navigator")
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
            .children(menu)
    }
}
