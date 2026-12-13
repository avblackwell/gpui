//! Components: the library of built-in QML types, grouped like Qt Design Studio's
//! Components view. Type in the search box to filter. Drag a component onto the canvas or
//! a navigator row to add it there, or double-click it to add it to the selection.

use std::collections::HashSet;

use gpui::{
    div, prelude::*, px, ClickEvent, Context, Entity, IntoElement, Render, SharedString, Window,
};
use scene::catalog::{self, Component, GROUPS};

use crate::commands;
use crate::document::Document;
use crate::text_field::TextField;
use crate::theme;

/// What is carried while a component is dragged out of the library. It renders as the
/// chip that follows the pointer.
#[derive(Clone, Debug)]
pub struct DraggedComponent {
    pub type_name: &'static str,
    pub label: &'static str,
}

impl Render for DraggedComponent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(theme::selection())
            .border_1()
            .border_color(theme::accent())
            .text_xs()
            .text_color(theme::text())
            .child(icon(self.label))
            .child(self.label)
    }
}

pub struct Components {
    document: Entity<Document>,
    search: Entity<TextField>,
    /// Groups the user folded. Ignored while searching, so every match shows.
    collapsed: HashSet<&'static str>,
    /// Whether the Modules section is open. Folded at first, to leave the library room.
    modules_open: bool,
    /// Whether the Add Module list is open.
    adding_module: bool,
}

impl Components {
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Search");
            field
        });
        // Created components join the library.
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self {
            document,
            search,
            collapsed: HashSet::new(),
            modules_open: false,
            adding_module: false,
        }
    }

    /// Imports `module` into the file, as one undo step.
    pub fn add_module(&mut self, module: String, cx: &mut Context<Self>) {
        self.adding_module = false;
        self.document.update(cx, |doc, cx| {
            let _ = doc.transact(format!("Add module {module}"), None, cx, |tx| {
                tx.apply(scene::Op::AddImport { module })
            });
        });
        cx.notify();
    }

    /// Removes the import of `module`, unless something in the file needs it.
    pub fn remove_module(&mut self, module: &str, cx: &mut Context<Self>) {
        self.document
            .update(cx, |doc, cx| match doc.scene().remove_module_ops(module) {
                Ok(ops) => {
                    let _ = doc.transact(format!("Remove module {module}"), None, cx, |tx| {
                        ops.into_iter().try_for_each(|op| tx.apply(op))
                    });
                }
                Err(scene::RemoveModuleError::InUse(users)) => doc.report_error(
                    format!(
                        "{module} cannot be removed: the file uses {}.",
                        users.join(", ")
                    ),
                    cx,
                ),
                Err(scene::RemoveModuleError::NotImported) => {}
            });
    }

    /// The Modules section: the file's imports, each removable, and Add Module.
    fn modules(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let scene = self.document.read(cx).scene();
        let imported = scene.imported_modules();
        let importable = scene.importable_modules();
        let open = self.modules_open;
        let header = div()
            .id("components-modules")
            .debug_selector(|| "components-modules".into())
            .flex()
            .items_center()
            .gap_1()
            .h(theme::ROW_HEIGHT)
            .px_2()
            .text_xs()
            .text_color(theme::text_muted())
            .cursor_pointer()
            .hover(|h| h.text_color(theme::text()))
            .child(if open { "▾" } else { "▸" })
            .child(format!("Modules ({})", imported.len()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.modules_open = !this.modules_open;
                cx.notify();
            }));
        let mut section = div().flex().flex_col().flex_none().child(header);
        if !open {
            return section;
        }
        let chips = imported.into_iter().enumerate().map(|(ix, module)| {
            let remove = module.clone();
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .rounded_sm()
                .bg(theme::header_bg())
                .text_xs()
                .text_color(theme::text())
                .child(module)
                .child(
                    div()
                        .id(("remove-module", ix))
                        .debug_selector(move || format!("remove-module-{ix}"))
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|b| b.text_color(theme::text()))
                        .child("✕")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.remove_module(&remove, cx)),
                        ),
                )
        });
        let add = div()
            .id("add-module")
            .debug_selector(|| "add-module".into())
            .px_1()
            .rounded_sm()
            .text_xs()
            .text_color(theme::accent())
            .cursor_pointer()
            .hover(|b| b.bg(theme::header_bg()))
            .child("+ Add Module")
            .on_click(cx.listener(|this, _, _, cx| {
                this.adding_module = !this.adding_module;
                cx.notify();
            }));
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .px_2()
                .pb_1()
                .children(chips)
                .child(add),
        );
        if self.adding_module {
            let rows = importable.into_iter().enumerate().map(|(ix, module)| {
                let add = module.clone();
                div()
                    .id(("module-option", ix))
                    .debug_selector(move || format!("module-option-{ix}"))
                    .px_2()
                    .h(theme::ROW_HEIGHT)
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(theme::text())
                    .cursor_pointer()
                    .hover(|b| b.bg(theme::selection()))
                    .child(module)
                    .on_click(cx.listener(move |this, _, _, cx| this.add_module(add.clone(), cx)))
            });
            section = section.child(
                div()
                    .id("module-options")
                    .mx_2()
                    .mb_1()
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .rounded_sm()
                    .border_1()
                    .border_color(theme::text_muted())
                    .bg(theme::field_bg())
                    .children(rows),
            );
        }
        section
    }

    #[cfg(test)]
    pub fn search_field(&self) -> &Entity<TextField> {
        &self.search
    }

    /// The groups to show and their components, for the current search.
    /// The project's own components come last, under "My Components".
    pub fn visible(&self, cx: &gpui::App) -> Vec<(&'static str, Vec<Component>)> {
        let query = self.search.read(cx).text();
        let matches = catalog::search(query);
        let scene = self.document.read(cx).scene();
        let mine: Vec<Component> = scene::components::components(scene.types())
            .into_iter()
            .filter_map(|info| catalog::project_component(scene, info.name))
            .filter(|c| c.matches(query))
            .collect();
        GROUPS
            .iter()
            .map(|group| {
                let items = matches.iter().filter(|c| c.group == *group);
                (*group, items.map(|c| (*c).clone()).collect::<Vec<_>>())
            })
            .chain([(scene::components::GROUP, mine)])
            .filter(|(_, items)| !items.is_empty())
            .collect()
    }

    fn tile(&self, component: &Component, cx: &mut Context<Self>) -> impl IntoElement {
        let type_name = component.type_name;
        div()
            .id(SharedString::from(format!("component-{type_name}")))
            .debug_selector(|| format!("component-{type_name}"))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w(px(72.))
            .py_1()
            .rounded_sm()
            .cursor_grab()
            .hover(|tile| tile.bg(theme::header_bg()))
            .child(icon(component.label))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(10.))
                    .text_color(theme::text())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(component.label),
            )
            .on_drag(
                DraggedComponent {
                    type_name,
                    label: component.label,
                },
                |dragged, _, _, cx| cx.new(|_| dragged.clone()),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    commands::add_item(&this.document, type_name, cx);
                }
            }))
    }
}

/// A small square with the component's initials, standing in for Qt's icons.
fn icon(label: &str) -> impl IntoElement {
    let initials: String = label
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded_sm()
        .border_1()
        .border_color(theme::text_muted())
        .text_xs()
        .text_color(theme::text())
        .child(initials)
}

impl Render for Components {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.search.read(cx).text().trim().is_empty();
        let groups = self.visible(cx);
        let modules = self.modules(cx);

        let search_row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .p_1()
            .child(
                div()
                    .flex_1()
                    .h(px(22.))
                    .rounded_sm()
                    .bg(theme::field_bg())
                    .text_xs()
                    .text_color(theme::text())
                    .child(self.search.clone()),
            )
            .when(searching, |row| {
                row.child(
                    div()
                        .id("components-clear-search")
                        .px_1()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|b| b.text_color(theme::text()))
                        .child("✕")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search.update(cx, |field, cx| field.set_text("", cx));
                        })),
                )
            });

        let mut list = div()
            .id("components-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_2();
        if groups.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("No components match."),
            );
        }
        for (group, components) in groups {
            let open = searching || !self.collapsed.contains(group);
            let header = div()
                .id(SharedString::from(format!("components-group-{group}")))
                .flex()
                .items_center()
                .gap_1()
                .h(theme::ROW_HEIGHT)
                .px_2()
                .text_xs()
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|h| h.text_color(theme::text()))
                .child(if open { "▾" } else { "▸" })
                .child(group)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.collapsed.remove(group) {
                        this.collapsed.insert(group);
                    }
                    cx.notify();
                }));
            list = list.child(header);
            if open {
                let tiles: Vec<_> = components
                    .iter()
                    .map(|component| self.tile(component, cx).into_any_element())
                    .collect();
                list = list.child(div().flex().flex_wrap().px_1().children(tiles));
            }
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(search_row)
            .child(list)
            .child(
                div()
                    .border_t_1()
                    .border_color(theme::header_bg())
                    .child(modules),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, MouseButton, Point, TestAppContext, VisualTestContext};
    use scene::{ItemId, PropValue};

    use crate::document::Document;
    use crate::workspace::Workspace;
    use gpui::Entity;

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

    /// Presses on `from`, moves to `to` with the button held and releases there.
    fn drag(from: &'static str, to: &'static str, cx: &mut VisualTestContext) {
        let from = cx
            .debug_bounds(from)
            .unwrap_or_else(|| panic!("no {from}"))
            .center();
        let to = cx
            .debug_bounds(to)
            .unwrap_or_else(|| panic!("no {to}"))
            .center();
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        let step = Point::new(from.x + gpui::px(10.), from.y + gpui::px(10.));
        cx.simulate_mouse_move(step, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn modules_are_added_and_removed_from_the_modules_section(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let click = |selector: String, cx: &mut VisualTestContext| {
            let at = cx
                .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
        };
        let imported = |cx: &mut VisualTestContext| {
            document.read_with(cx, |doc, _| doc.scene().imported_modules())
        };
        let before = imported(cx);
        // The first module offered (the list is sorted, and scrolls past a few).
        let first = document.read_with(cx, |doc, _| doc.scene().importable_modules()[0].clone());
        click("components-modules".into(), cx);
        click("add-module".into(), cx);
        click("module-option-0".into(), cx);
        let mut expected = before.clone();
        expected.push(first.clone());
        assert_eq!(imported(cx), expected);
        assert!(
            cx.debug_bounds("module-option-0").is_none(),
            "the list closes"
        );
        document.read_with(cx, |doc, _| {
            assert!(doc.scene().to_qml().contains(&format!("import {first}\n")));
            assert_eq!(
                doc.undo_label(),
                Some(format!("Add module {first}").as_str())
            );
        });
        // Removing it takes the line out again.
        click(format!("remove-module-{}", before.len()), cx);
        assert_eq!(imported(cx), before);
        // QtQuick is used by every item, so it stays, with an error instead.
        click("remove-module-0".into(), cx);
        assert_eq!(imported(cx), before);
    }

    #[gpui::test]
    fn dragging_onto_a_navigator_row_adds_inside_containers_with_undo(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let start = document.read_with(cx, |doc, _| doc.scene().clone());
        let header = id(&document, "header", cx);

        // The header is a Rectangle, a container: the new item goes inside it, last.
        drag("component-MouseArea", "navigator-header", cx);
        document.read_with(cx, |doc, cx| {
            let scene = doc.scene();
            let added = scene.find_by_name("mouseArea1").expect("added");
            assert_eq!(added.parent, Some(header));
            assert_eq!(scene.item(header).unwrap().children.last(), Some(&added.id));
            assert_eq!(added.props["width"], PropValue::Number(100.));
            assert_eq!(doc.selection().read(cx).items(), [added.id]);
            assert_eq!(doc.undo_label(), Some("Add Mouse Area"));
        });

        // The title is a Text: the new item goes right after it. (Tiles further down the
        // library are scrolled out of view in the test window.)
        let title = id(&document, "title", cx);
        drag("component-Image", "navigator-title", cx);
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let added = scene.find_by_name("image1").expect("added");
            let siblings = &scene.item(header).unwrap().children;
            let at = siblings.iter().position(|c| *c == title).unwrap();
            assert_eq!(siblings[at + 1], added.id);
        });

        document.update(cx, |doc, cx| {
            doc.undo(cx);
            doc.undo(cx);
        });
        document.read_with(cx, |doc, _| assert_eq!(doc.scene(), &start));
    }

    #[gpui::test]
    fn dropping_on_the_canvas_adds_inside_the_container_under_the_pointer(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let start = document.read_with(cx, |doc, _| doc.scene().clone());
        let content = id(&document, "content", cx);

        // The surface's center is the screen's center (240, 160), over the submit button
        // in the `content` Column: the button is not a container, the Column is.
        drag("component-Rectangle", "canvas-surface", cx);
        document.read_with(cx, |doc, cx| {
            let added = doc.scene().find_by_name("rectangle1").expect("added");
            assert_eq!(added.parent, Some(content));
            assert_eq!(
                doc.scene().item(content).unwrap().children.last(),
                Some(&added.id)
            );
            // In the Column's coordinates: it sits at (120, 110).
            assert_eq!(added.props["x"], PropValue::Number(120.));
            assert_eq!(added.props["y"], PropValue::Number(50.));
            assert_eq!(doc.selection().read(cx).items(), [added.id]);
        });

        // Over the screen's empty area, it goes in the root.
        let surface = cx.debug_bounds("canvas-surface").unwrap();
        let center = surface.center();
        let target = Point::new(center.x - gpui::px(200.), center.y + gpui::px(60.));
        let from = cx.debug_bounds("component-Item").unwrap().center();
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(
            Point::new(from.x + gpui::px(10.), from.y),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            let added = doc.scene().find_by_name("item1").expect("added");
            assert_eq!(added.parent, Some(doc.scene().root()));
            assert_eq!(added.props["x"], PropValue::Number(40.));
            assert_eq!(added.props["y"], PropValue::Number(220.));
        });

        document.update(cx, |doc, cx| {
            doc.undo(cx);
            doc.undo(cx);
        });
        document.read_with(cx, |doc, _| assert_eq!(doc.scene(), &start));
    }

    #[gpui::test]
    fn adding_a_layout_imports_its_module_in_the_same_step(cx: &mut TestAppContext) {
        let (workspace, document, cx) = setup(cx);
        let start = document.read_with(cx, |doc, _| doc.scene().clone());
        assert!(!document.read_with(cx, |doc, _| doc.scene().has_import("QtQuick.Layouts")));
        // Search, so the tile is in view.
        let components = workspace.read_with(cx, |ws, _| ws.components().clone());
        let field = components.read_with(cx, |c, _| c.search_field().clone());
        field.update_in(cx, |field, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(field, cx), cx)
        });
        cx.simulate_input("RowLayout");
        cx.run_until_parked();

        drag("component-RowLayout", "navigator-screen01", cx);
        document.read_with(cx, |doc, _| {
            let added = doc.scene().find_by_name("rowLayout1").expect("added");
            assert_eq!(added.parent, Some(doc.scene().root()));
            assert!(doc.scene().has_import("QtQuick.Layouts"));
            assert!(doc.scene().to_qml().contains("import QtQuick.Layouts\n"));
        });

        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene(), &start);
            assert!(!doc.scene().has_import("QtQuick.Layouts"));
        });
    }

    #[gpui::test]
    fn double_click_adds_to_the_selection(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        let content = id(&document, "content", cx);
        document.update(cx, |doc, cx| {
            doc.selection().update(cx, |s, cx| s.select(content, cx))
        });
        let tile = cx.debug_bounds("component-Rectangle").unwrap().center();
        cx.simulate_event(gpui::MouseDownEvent {
            position: tile,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: tile,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 2,
        });
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            let added = doc.scene().find_by_name("rectangle1").expect("added");
            assert_eq!(added.parent, Some(content));
        });
    }

    #[gpui::test]
    fn search_filters_groups_and_components(cx: &mut TestAppContext) {
        let (workspace, _, cx) = setup(cx);
        let components = workspace.read_with(cx, |w, _| w.components().clone());
        let names = |cx: &mut VisualTestContext| {
            components.read_with(cx, |c, cx| {
                c.visible(cx)
                    .into_iter()
                    .map(|(group, items)| {
                        (group, items.iter().map(|c| c.type_name).collect::<Vec<_>>())
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(names(cx).len(), scene::catalog::GROUPS.len());

        let field = components.read_with(cx, |c, _| c.search_field().clone());
        field.update_in(cx, |field, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(field, cx), cx)
        });
        cx.simulate_input("layout");
        let found = names(cx);
        assert_eq!(
            found,
            [(
                "Layout",
                vec!["RowLayout", "ColumnLayout", "GridLayout", "StackLayout"]
            )]
        );
        // Hidden components cannot be dragged.
        assert!(cx.debug_bounds("component-Rectangle").is_none());
        assert!(cx.debug_bounds("component-GridLayout").is_some());

        cx.simulate_input("zzz");
        assert!(names(cx).is_empty());
    }
}
