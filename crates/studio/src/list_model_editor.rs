//! The List Model editor: a dialog that edits a list model as a grid, one row per
//! `ListElement` and one column per role. Rows and columns can be added, removed and
//! moved, and roles renamed. It edits a ListModel item or a view's inline model; for a
//! view without one, applying creates it. Applying is one undo step.

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, FontWeight, IntoElement, Render, Window,
};
use scene::list_model::{is_view, valid_role, value_source, value_text, ListElement};
use scene::{ItemId, Op, PropValue, SceneDocument, Value};

use crate::document::Document;
use crate::panels::small_button;
use crate::text_field::TextField;
use crate::theme;

/// The item whose elements a view shows: a ListModel item its `model` names, or the view
/// itself for an inline model (or a view with no model yet). `None` when the view's
/// model is something else, such as a number or a JavaScript array.
pub fn model_target(doc: &SceneDocument, id: ItemId) -> Option<ItemId> {
    let item = doc.item(id)?;
    if item.type_name == scene::list_model::LIST_MODEL {
        return Some(id);
    }
    if !is_view(&item.type_name) {
        return None;
    }
    if doc.inline_model(id).is_some() {
        return Some(id);
    }
    match item.props.get("model") {
        None => Some(id),
        Some(PropValue::Binding(_)) => match scene::Evaluator::new(doc, None).value(id, "model") {
            Value::Item(model) if doc.list_elements(model).is_some() => Some(model),
            _ => None,
        },
        // A count: the editor replaces it with an inline model.
        Some(PropValue::Int(_) | PropValue::Number(_)) => Some(id),
        Some(_) => None,
    }
}

pub struct ListModelEditor {
    document: Entity<Document>,
    target: Option<ItemId>,
    roles: Vec<Entity<TextField>>,
    rows: Vec<Vec<Entity<TextField>>>,
    /// The selected row and column, for removing and moving.
    row: usize,
    column: usize,
    error: Option<String>,
    return_focus: Option<gpui::FocusHandle>,
}

impl ListModelEditor {
    pub fn new(document: Entity<Document>) -> Self {
        Self {
            document,
            target: None,
            roles: Vec::new(),
            rows: Vec::new(),
            row: 0,
            column: 0,
            error: None,
            return_focus: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    /// Opens the editor on the model `id` shows. Reports why when it cannot.
    pub fn open(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.document.read(cx).scene();
        let Some(target) = model_target(doc, id) else {
            let name = doc.item(id).map(|i| i.name.clone()).unwrap_or_default();
            self.document.update(cx, |doc, cx| {
                doc.report_error(
                    format!("The model of {name} is not a list model the editor can show"),
                    cx,
                )
            });
            return;
        };
        let elements = doc
            .list_elements(target)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let mut roles = scene::list_model::roles(&elements);
        if roles.is_empty() {
            roles.push("name".into());
        }
        let field = |text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(text, window, cx))
        };
        self.roles = roles.iter().map(|r| field(r.clone(), window, cx)).collect();
        self.rows = elements
            .iter()
            .map(|element| {
                roles
                    .iter()
                    .map(|role| {
                        let text = element
                            .iter()
                            .find(|(r, _)| r == role)
                            .map(|(_, v)| value_text(v))
                            .unwrap_or_default();
                        field(text, window, cx)
                    })
                    .collect()
            })
            .collect();
        if self.rows.is_empty() {
            let row = roles
                .iter()
                .map(|_| field(String::new(), window, cx))
                .collect();
            self.rows.push(row);
        }
        self.row = 0;
        self.column = 0;
        self.error = None;
        self.return_focus = window.focused(cx);
        self.target = Some(target);
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        self.target = None;
        self.roles.clear();
        self.rows.clear();
        cx.notify();
    }

    fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row: Vec<_> = self
            .roles
            .iter()
            .map(|_| cx.new(|cx| TextField::new("", window, cx)))
            .collect();
        let at = (self.row + 1).min(self.rows.len());
        self.rows.insert(at, row);
        self.row = at;
        cx.notify();
    }

    fn remove_row(&mut self, cx: &mut Context<Self>) {
        if self.row < self.rows.len() {
            self.rows.remove(self.row);
            self.row = self.row.min(self.rows.len().saturating_sub(1));
            cx.notify();
        }
    }

    fn move_row(&mut self, down: bool, cx: &mut Context<Self>) {
        let other = if down {
            self.row + 1
        } else {
            self.row.wrapping_sub(1)
        };
        if other < self.rows.len() && self.row < self.rows.len() {
            self.rows.swap(self.row, other);
            self.row = other;
            cx.notify();
        }
    }

    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut n = self.roles.len() + 1;
        let taken: Vec<String> = self
            .roles
            .iter()
            .map(|f| f.read(cx).text().trim().to_string())
            .collect();
        while taken.contains(&format!("role{n}")) {
            n += 1;
        }
        let at = (self.column + 1).min(self.roles.len());
        self.roles.insert(
            at,
            cx.new(|cx| TextField::new(format!("role{n}"), window, cx)),
        );
        for row in &mut self.rows {
            row.insert(at, cx.new(|cx| TextField::new("", window, cx)));
        }
        self.column = at;
        cx.notify();
    }

    fn remove_column(&mut self, cx: &mut Context<Self>) {
        if self.roles.len() > 1 && self.column < self.roles.len() {
            self.roles.remove(self.column);
            for row in &mut self.rows {
                row.remove(self.column);
            }
            self.column = self.column.min(self.roles.len() - 1);
            cx.notify();
        }
    }

    fn move_column(&mut self, right: bool, cx: &mut Context<Self>) {
        let other = if right {
            self.column + 1
        } else {
            self.column.wrapping_sub(1)
        };
        if other < self.roles.len() {
            self.roles.swap(self.column, other);
            for row in &mut self.rows {
                row.swap(self.column, other);
            }
            self.column = other;
            cx.notify();
        }
    }

    /// The elements as typed, or why they cannot be applied.
    fn typed(&self, cx: &Context<Self>) -> Result<Vec<ListElement>, String> {
        let roles: Vec<String> = self
            .roles
            .iter()
            .map(|f| f.read(cx).text().trim().to_string())
            .collect();
        for (i, role) in roles.iter().enumerate() {
            if !valid_role(role) {
                return Err(format!(
                    "\"{role}\" cannot name a role: start with a lowercase letter and use letters, digits or _"
                ));
            }
            if roles[..i].contains(role) {
                return Err(format!("The role \"{role}\" is used twice"));
            }
        }
        Ok(self
            .rows
            .iter()
            .map(|row| {
                roles
                    .iter()
                    .zip(row)
                    .map(|(role, field)| (role.clone(), value_source(field.read(cx).text())))
                    .collect()
            })
            .collect())
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target else { return };
        let elements = match self.typed(cx) {
            Ok(elements) => elements,
            Err(err) => {
                self.error = Some(err);
                cx.notify();
                return;
            }
        };
        let result = self.document.update(cx, |doc, cx| {
            let has_count = doc
                .scene()
                .item(target)
                .is_some_and(|item| is_view(&item.type_name) && item.props.contains_key("model"));
            doc.transact("Edit List Model", None, cx, |tx| {
                if has_count {
                    tx.apply(Op::SetProp {
                        id: target,
                        state: None,
                        prop: "model".into(),
                        value: None,
                    })?;
                }
                tx.apply(Op::SetListElements {
                    id: target,
                    elements: Some(elements),
                })
            })
        });
        match result {
            Ok(_) => self.close(window, cx),
            Err(err) => {
                self.error = Some(format!("Could not apply: {err:?}"));
                cx.notify();
            }
        }
    }
}

impl Render for ListModelEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(target) = self.target else {
            return div().into_any_element();
        };
        let name = self
            .document
            .read(cx)
            .scene()
            .item(target)
            .map(|i| i.name.clone())
            .unwrap_or_default();
        const CELL: f32 = 120.;
        let cell = || div().w(px(CELL)).flex_none().h(px(20.)).px_0p5();

        let mut header = div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().w(px(24.)).flex_none());
        for (ci, role) in self.roles.iter().enumerate() {
            header = header.child(
                cell()
                    .id(("lm-role", ci))
                    .rounded_sm()
                    .when(ci == self.column, |c| c.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.column = ci;
                        cx.notify();
                    }))
                    .child(role.clone()),
            );
        }
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(ri, row)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(("lm-row", ri))
                            .w(px(24.))
                            .flex_none()
                            .text_color(theme::text_muted())
                            .rounded_sm()
                            .cursor_pointer()
                            .when(ri == self.row, |c| {
                                c.bg(theme::selection()).text_color(theme::text())
                            })
                            .child(format!("{}", ri + 1))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.row = ri;
                                cx.notify();
                            })),
                    )
                    .children(
                        row.iter()
                            .map(|field| cell().child(field.clone()).into_any_element()),
                    )
                    .into_any_element()
            })
            .collect();

        let has_rows = !self.rows.is_empty();
        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                small_button("lm-add-row", "+ Row", true)
                    .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))),
            )
            .child(
                small_button("lm-remove-row", "− Row", has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_row(cx))),
            )
            .child(
                small_button("lm-row-up", "Row ↑", has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.move_row(false, cx))),
            )
            .child(
                small_button("lm-row-down", "Row ↓", has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.move_row(true, cx))),
            )
            .child(div().w(px(8.)))
            .child(
                small_button("lm-add-column", "+ Column", true)
                    .on_click(cx.listener(|this, _, window, cx| this.add_column(window, cx))),
            )
            .child(
                small_button("lm-remove-column", "− Column", self.roles.len() > 1)
                    .on_click(cx.listener(|this, _, _, cx| this.remove_column(cx))),
            )
            .child(
                small_button("lm-column-left", "Column ←", true)
                    .on_click(cx.listener(|this, _, _, cx| this.move_column(false, cx))),
            )
            .child(
                small_button("lm-column-right", "Column →", true)
                    .on_click(cx.listener(|this, _, _, cx| this.move_column(true, cx))),
            );

        let dialog = div()
            .id("list-model-editor")
            .min_w(px(460.))
            .max_w(px(900.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_md()
            .shadow_lg()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_sm()
                    .child(format!("Edit List Model: {name}")),
            )
            .child(tools)
            .child(
                div()
                    .id("lm-grid")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .max_h(px(420.))
                    .overflow_scroll()
                    .child(header.font_weight(FontWeight::SEMIBOLD))
                    .children(rows),
            )
            .child(div().text_color(theme::text_muted()).child(
                "Click a column's name to select it; type in it to rename the role. Text is saved as a string, numbers and true or false as they are.",
            ))
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_color(gpui::red()).child(e)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(
                        small_button("lm-cancel", "Cancel", true)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("lm-apply", "Apply", true)
                            .bg(theme::accent())
                            .text_color(gpui::white())
                            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
                    ),
            );

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(dialog)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_find_the_model_they_show() {
        let doc = SceneDocument::from_qml(
            "import QtQuick\n\nItem {\n    id: root\n\n    ListModel {\n        id: fruit\n    }\n\n    ListView {\n        id: byName\n        model: fruit\n    }\n\n    ListView {\n        id: counted\n        model: 3\n    }\n\n    ListView {\n        id: array\n        model: [1, 2]\n    }\n\n    GridView {\n        id: inline\n        model: ListModel {\n            ListElement { a: 1 }\n        }\n    }\n\n    Rectangle {\n        id: other\n    }\n}\n",
        )
        .unwrap()
        .document;
        let id = |name| doc.find_by_name(name).unwrap().id;
        assert_eq!(model_target(&doc, id("byName")), Some(id("fruit")));
        assert_eq!(model_target(&doc, id("fruit")), Some(id("fruit")));
        assert_eq!(model_target(&doc, id("counted")), Some(id("counted")));
        assert_eq!(model_target(&doc, id("inline")), Some(id("inline")));
        assert_eq!(model_target(&doc, id("array")), None);
        assert_eq!(model_target(&doc, id("other")), None);
    }
}
