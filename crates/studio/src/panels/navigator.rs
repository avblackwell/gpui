//! Navigator: the tree of items in the document, with the tools to arrange it: move items
//! in and out of parents (arrows, or drag a row onto another), arrange their order, hide
//! them on the canvas, lock them, isolate the selection and export items as aliases.
//! Dropping a component from the library onto a row adds it inside that item if it is a
//! container, else right after it; dropping below the rows adds it to the root.
//!
//! Rows with children fold and unfold. Dragging rows onto the top or bottom edge of
//! another row places them before or after it; onto its middle, inside it. Hovering a row
//! shows a preview of the item. The ⋯ menu's display options colour icons by kind, list
//! the items each item's properties refer to as reference rows, hide invisible items and
//! list children topmost first.

use std::collections::HashSet;

use gpui::{
    anchored, deferred, div, prelude::*, px, uniform_list, App, Context, Entity, FocusHandle, Hsla,
    IntoElement, MouseButton, Pixels, Point, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window,
};
use scene::{Evaluator, ItemId};

use super::assets::AssetDrag;
use super::components::DraggedComponent;
use super::{panel_header, small_button};
use crate::actions::{
    EditAnnotation, EditFileAnnotation, EditListModel, IsolateSelection, JumpToCode, ShowAll,
};
use crate::commands;
use crate::document::{DocEvent, Document};
use crate::navigator_commands::{self as nav, Arrange, DropZone, Flag};
use crate::render::{GpuiMeasure, SceneRenderer};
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

/// The hover preview of one item: its drawing, scaled to fit, with its name, type and
/// size.
pub struct ItemPreview {
    document: Entity<Document>,
    id: ItemId,
}

/// The largest a hover preview is drawn.
const PREVIEW_SIZE: (f64, f64) = (220., 160.);

impl Render for ItemPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
            base_dir: doc.path().and_then(|p| p.parent()).map(|p| p.to_path_buf()),
        };
        let eval = Evaluator::with_measure(doc.scene(), doc.active_state(), &measure)
            .with_timeline(doc.timeline(), doc.frame());
        let size = eval.geometry(self.id).size;
        let scale = if size.x > 0. && size.y > 0. {
            (PREVIEW_SIZE.0 / size.x)
                .min(PREVIEW_SIZE.1 / size.y)
                .min(1.)
        } else {
            1.
        };
        let mut renderer = SceneRenderer {
            eval: &eval,
            base_dir: doc
                .path()
                .and_then(|path| path.parent())
                .map(|dir| dir.to_path_buf()),
            boxes: Vec::new(),
            scale,
            hidden: HashSet::new(),
            bare: HashSet::new(),
            force_visible: Some(self.id),
            instances: None,
            requests: Vec::new(),
            current: None,
        };
        let drawing = renderer.render_alone(self.id);
        let caption = doc.scene().item(self.id).map_or(String::new(), |item| {
            format!(
                "{} · {} · {}×{}",
                item.name,
                item.type_name,
                size.x.round(),
                size.y.round()
            )
        });
        div()
            .debug_selector(|| "item-preview".into())
            .p_1()
            .flex()
            .flex_col()
            .gap_1()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_md()
            .text_xs()
            .text_color(theme::text_muted())
            .when_some(drawing, |d, drawing| {
                d.child(div().bg(theme::canvas_bg()).child(drawing))
            })
            .child(caption)
    }
}

pub struct Navigator {
    document: Entity<Document>,
    selection: Entity<Selection>,
    /// The rows showing: the tree in `options`' order and filter, without the children
    /// of folded items.
    rows: Vec<nav::TreeRow>,
    options: nav::TreeOptions,
    /// Items whose children are folded away.
    collapsed: HashSet<ItemId>,
    /// Where dragged rows would land, while a row drag is over the tree.
    drop_hint: Option<(ItemId, DropZone)>,
    scroll: UniformListScrollHandle,
    /// Colour each item's icon by its kind.
    colorize: bool,
    /// The open context or Arrange menu, at a place in the panel.
    menu: Option<Point<Pixels>>,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 2],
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
        let on_change = cx.subscribe(&document, |this, document, event: &DocEvent, cx| {
            let DocEvent::Changed {
                structure_changed, ..
            } = event;
            if *structure_changed {
                let scene = document.read(cx).scene();
                this.collapsed.retain(|id| scene.item(*id).is_some());
            }
            // References and visibility follow property values, so any change counts.
            this.update_rows(cx);
        });
        let on_select = cx.observe(&selection, |this, _, cx| this.reveal_selection(cx));
        let mut this = Self {
            document,
            selection,
            rows: Vec::new(),
            options: nav::TreeOptions::default(),
            collapsed: HashSet::new(),
            drop_hint: None,
            scroll: UniformListScrollHandle::new(),
            colorize: true,
            menu: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: [on_change, on_select],
        };
        this.update_rows(cx);
        this
    }

    fn update_rows(&mut self, cx: &App) {
        let doc = self.document.read(cx);
        self.rows = nav::tree_rows(doc.scene(), &self.collapsed, self.options, |id| {
            doc.resolve(id, "visible")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        });
    }

    /// Changes how the tree is listed.
    pub fn set_options(&mut self, options: nav::TreeOptions, cx: &mut Context<Self>) {
        self.options = options;
        self.update_rows(cx);
        cx.notify();
    }

    /// Folds or unfolds an item's children.
    pub fn toggle_collapsed(&mut self, id: ItemId, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.update_rows(cx);
        cx.notify();
    }

    /// Unfolds the parents of the selected items, wherever they were selected, and
    /// scrolls the first one into view.
    fn reveal_selection(&mut self, cx: &mut Context<Self>) {
        let selected = self.selection.read(cx).items().to_vec();
        let scene = self.document.read(cx).scene();
        let mut changed = false;
        for id in &selected {
            let mut parent = scene.item(*id).and_then(|i| i.parent);
            while let Some(p) = parent {
                changed |= self.collapsed.remove(&p);
                parent = scene.item(p).and_then(|i| i.parent);
            }
        }
        if changed {
            self.update_rows(cx);
        }
        if let Some(ix) = selected.first().and_then(|id| {
            self.rows
                .iter()
                .position(|row| row.id == *id && row.reference.is_none())
        }) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
        }
        cx.notify();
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
    ) -> Vec<gpui::AnyElement> {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let selection = self.selection.read(cx);
        let selected_ids = selection.items().to_vec();
        let colorize = self.colorize;
        self.rows[range.clone()]
            .iter()
            .zip(range)
            .filter_map(|(row, ix)| {
                let (id, depth) = (row.id, row.depth);
                let item = scene.item(id)?;
                if let Some(prop) = &row.reference {
                    // A reference row: the item a property of the row's owner names.
                    return Some(
                        div()
                            .id(("navigator-ref", ix))
                            .debug_selector(|| format!("navigator-ref-{prop}-{}", item.name))
                            .flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .h(theme::ROW_HEIGHT)
                            .pl(px(16. + 14. * depth as f32))
                            .text_xs()
                            .text_color(theme::text_muted())
                            .cursor_pointer()
                            .hover(|row| row.bg(theme::header_bg()))
                            .child("↪")
                            .child(div().italic().child(format!("{prop}:")))
                            .child(div().text_color(theme::text()).child(item.name.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selection.update(cx, |s, cx| s.select(id, cx));
                            }))
                            .into_any_element(),
                    );
                }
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
                let has_children = !item.children.is_empty();
                let folded = self.collapsed.contains(&id);
                let hint = self
                    .drop_hint
                    .filter(|(target, _)| *target == id && cx.has_active_drag())
                    .map(|(_, zone)| zone);
                let document = self.document.clone();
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
                        .pl(px(2. + 14. * depth as f32))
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
                        .when_some(hint, |row, zone| match zone {
                            DropZone::Into => row.border_1().border_color(theme::accent()),
                            DropZone::Before => row.border_t_2().border_color(theme::accent()),
                            DropZone::After => row.border_b_2().border_color(theme::accent()),
                        })
                        .on_drag_move(cx.listener(
                            move |this, event: &gpui::DragMoveEvent<RowDrag>, _, cx| {
                                let bounds = event.bounds;
                                if !bounds.contains(&event.event.position) {
                                    return;
                                }
                                let fraction = (event.event.position.y - bounds.top())
                                    / bounds.size.height.max(px(1.));
                                let zone = DropZone::at(fraction, is_root);
                                let ids = &event.drag(cx).0;
                                let doc = this.document.read(cx);
                                let hint =
                                    nav::can_drop(doc.scene(), ids, id, zone).then_some((id, zone));
                                if this.drop_hint != hint {
                                    this.drop_hint = hint;
                                    cx.notify();
                                }
                            },
                        ))
                        .on_drop(cx.listener(move |this, drag: &RowDrag, _, cx| {
                            let zone = match this.drop_hint.take() {
                                Some((target, zone)) if target == id => zone,
                                _ => DropZone::Into,
                            };
                            nav::drop_rows(&this.document, drag.0.clone(), id, zone, cx);
                        }))
                        .tooltip(move |_, cx| {
                            let document = document.clone();
                            cx.new(|_| ItemPreview { document, id }).into()
                        })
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
                        .child(
                            div()
                                .id(("nav-fold", ix))
                                .debug_selector(|| format!("nav-fold-{}", item.name))
                                .w(px(12.))
                                .flex()
                                .justify_center()
                                .text_color(theme::text_muted())
                                .when(has_children, |d| {
                                    d.cursor_pointer()
                                        .child(if folded { "▸" } else { "▾" })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_collapsed(id, cx);
                                        }))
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
                        )
                        .into_any_element(),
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
                .debug_selector(move || id.to_string())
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
        // Display options, ticked when on.
        let options = self.options;
        let colorize = self.colorize;
        let tick = |on: bool, label: &str| format!("{}  {label}", if on { "✓" } else { "  " });
        menu = menu
            .child(
                row("nav-opt-color", tick(colorize, "Colorize Icons"), true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.colorize = !this.colorize;
                        close(this, cx);
                    },
                )),
            )
            .child(
                row(
                    "nav-opt-refs",
                    tick(options.references, "Show Reference Nodes"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut o = this.options;
                    o.references = !o.references;
                    this.set_options(o, cx);
                    close(this, cx);
                })),
            )
            .child(
                row(
                    "nav-opt-invisible",
                    tick(options.show_invisible, "Show Invisible Items"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut o = this.options;
                    o.show_invisible = !o.show_invisible;
                    this.set_options(o, cx);
                    close(this, cx);
                })),
            )
            .child(
                row(
                    "nav-opt-reverse",
                    tick(options.reverse, "Reverse Order (Topmost First)"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut o = this.options;
                    o.reverse = !o.reverse;
                    this.set_options(o, cx);
                    close(this, cx);
                })),
            )
            .child(div().my_1().h(px(1.)).bg(theme::border()));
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
                row(
                    "nav-extract-component",
                    "Extract Component".into(),
                    is_instance,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    crate::component_commands::extract_component(&this.document, cx);
                    close(this, cx);
                })),
            )
            .child(
                row(
                    "nav-merge-template",
                    "Merge File with Template…".into(),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Merge".into()),
                    });
                    let document = this.document.clone();
                    cx.spawn(async move |_, cx| {
                        if let Ok(Ok(Some(paths))) = prompt.await {
                            if let Some(path) = paths.first() {
                                cx.update(|cx| {
                                    crate::component_commands::merge_with_template(
                                        &document, path, cx,
                                    )
                                });
                            }
                        }
                    })
                    .detach();
                })),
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
                            small_button("navigator-arrange", "⋯", true)
                                .debug_selector(|| "navigator-arrange".into())
                                .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                                    let p = event.position();
                                    this.menu = Some(p);
                                    cx.notify();
                                })),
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
                .track_scroll(&self.scroll)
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

#[cfg(test)]
mod tests {
    use gpui::{px, Entity, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext};
    use scene::ItemId;

    use crate::document::Document;
    use crate::workspace::Workspace;

    fn setup(
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, Entity<Document>, &mut VisualTestContext) {
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let document = workspace.read_with(cx, |workspace, _| workspace.document().clone());
        cx.run_until_parked();
        (workspace, document, cx)
    }

    fn id(document: &Entity<Document>, name: &str, cx: &mut VisualTestContext) -> ItemId {
        document.read_with(cx, |doc, _| doc.scene().find_by_name(name).unwrap().id)
    }

    /// Drags the row `from` to a point `fraction` of the way down the row `to`.
    fn drag_row(from: &str, to: &str, fraction: f32, cx: &mut VisualTestContext) {
        let from = cx.debug_bounds(format!("navigator-{from}").leak()).unwrap();
        let to = cx.debug_bounds(format!("navigator-{to}").leak()).unwrap();
        let start = from.center();
        let end = Point::new(to.center().x, to.top() + to.size.height * fraction);
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        let step = Point::new(start.x + px(10.), start.y + px(4.));
        cx.simulate_mouse_move(step, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    fn siblings(
        document: &Entity<Document>,
        of: ItemId,
        cx: &mut VisualTestContext,
    ) -> Vec<ItemId> {
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let parent = scene.item(of).unwrap().parent.unwrap();
            scene.item(parent).unwrap().children.clone()
        })
    }

    #[gpui::test]
    fn dragging_a_row_to_the_edge_of_another_reorders(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let (header, title) = (id(&document, "header", cx), id(&document, "title", cx));
        let before = siblings(&document, title, cx);
        let (parent, others): (ItemId, Vec<ItemId>) = document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let parent = scene.item(title).unwrap().parent.unwrap();
            (parent, scene.item(parent).unwrap().children.clone())
        });
        assert_eq!(
            parent, header,
            "the starter screen's title sits in its header"
        );
        assert!(others.len() >= 2, "{others:?}");
        let first = others[0];
        let first_name =
            document.read_with(cx, |doc, _| doc.scene().item(first).unwrap().name.clone());
        assert_ne!(first, title);

        // The top edge of the first sibling: the title moves before it, still in the header.
        drag_row("title", &first_name, 0.1, cx);
        let after = siblings(&document, title, cx);
        assert_eq!(after.first(), Some(&title));
        // The bottom edge of the same row: just after it.
        drag_row("title", &first_name, 0.9, cx);
        let after = siblings(&document, title, cx);
        assert_eq!(&after[..2], &[first, title]);
        assert_eq!(after.len(), before.len());
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene().item(title).unwrap().parent, Some(header))
        });

        // The top edge of the header: the title moves out, just before it.
        drag_row("title", "header", 0.1, cx);
        let outer = siblings(&document, header, cx);
        let at = outer.iter().position(|c| *c == header).unwrap();
        assert!(at > 0 && outer[at - 1] == title, "{outer:?}");

        // The middle of the header: back inside it, last.
        drag_row("title", "header", 0.5, cx);
        assert_eq!(siblings(&document, title, cx).last(), Some(&title));
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene().item(title).unwrap().parent, Some(header))
        });
    }

    #[gpui::test]
    fn folding_hides_children_until_one_is_selected(cx: &mut TestAppContext) {
        let (workspace, document, cx) = setup(cx);
        let title = id(&document, "title", cx);
        assert!(cx.debug_bounds("navigator-title").is_some());
        let fold = cx.debug_bounds("nav-fold-header").unwrap().center();
        cx.simulate_click(fold, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("navigator-title").is_none(), "folded away");
        document.read_with(cx, |doc, cx| {
            assert!(
                doc.selection().read(cx).items().is_empty()
                    || !doc.selection().read(cx).contains(title)
            )
        });

        // Selecting the title elsewhere, as on the canvas, unfolds its parent.
        let selection = document.read_with(cx, |doc, _| doc.selection().clone());
        selection.update(cx, |s, cx| s.select(title, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("navigator-title").is_some(), "revealed");
        let _ = workspace;
    }

    #[gpui::test]
    fn hovering_a_row_previews_the_item(cx: &mut TestAppContext) {
        let (_, _, cx) = setup(cx);
        let row = cx.debug_bounds("navigator-header").unwrap().center();
        cx.simulate_mouse_move(row, None, Modifiers::none());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("item-preview").is_some(),
            "the preview shows after a pause"
        );
    }

    #[gpui::test]
    fn display_options_show_references_and_hide_invisible_items(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let (footer, header) = (id(&document, "footer", cx), id(&document, "header", cx));
        document.update(cx, |doc, cx| {
            doc.transact("test", None, cx, |tx| {
                tx.apply(scene::Op::SetFileBinding {
                    id: footer,
                    name: "anchors.fill".into(),
                    value: Some("header".into()),
                })?;
                tx.apply(scene::Op::SetProp {
                    id: footer,
                    state: None,
                    prop: "visible".into(),
                    value: Some(scene::PropValue::Bool(false)),
                })
            })
            .unwrap();
        });
        cx.run_until_parked();
        let click = |selector: &'static str, cx: &mut VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
        };
        assert!(cx
            .debug_bounds("navigator-ref-anchors.fill-header")
            .is_none());
        click("navigator-arrange", cx);
        click("nav-opt-refs", cx);
        assert!(cx
            .debug_bounds("navigator-ref-anchors.fill-header")
            .is_some());

        // A reference row selects the item it names.
        click("navigator-ref-anchors.fill-header", cx);
        document.read_with(cx, |doc, cx| {
            assert_eq!(doc.selection().read(cx).items(), [header])
        });

        assert!(cx.debug_bounds("navigator-footer").is_some());
        click("navigator-arrange", cx);
        click("nav-opt-invisible", cx);
        assert!(cx.debug_bounds("navigator-footer").is_none(), "invisible");
    }
}
