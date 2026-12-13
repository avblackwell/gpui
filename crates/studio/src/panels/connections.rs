//! Connections view: what the design does, in three tabs.
//!
//! - **Connections**: every signal connection in the document, as target, signal and
//!   action. Select one to pick its target and signal and build its action (Call Function,
//!   Assign, Change State, Set Property, Print Message), optionally under a condition with
//!   an else, or to edit its JavaScript as code.
//! - **Bindings**: the selected item's bound properties. Pick a source item and property or
//!   type an expression; ✕ removes the binding.
//! - **Properties**: the selected item's custom properties, with their type and value.

use std::collections::HashMap;

use gpui::{
    deferred, div, prelude::*, px, AnyElement, Context, Entity, FontWeight, IntoElement, Render,
    SharedString, Subscription, Window,
};
use scene::{
    default_value, Action, Compare, Comparison, ConnectionId, ConnectionTarget, CustomProperty,
    ItemId, PropValue, SceneDocument, Statement, CUSTOM_PROPERTY_TYPES,
};

use super::small_button;
use crate::code::editor::{CodeEditor, CodeEditorEvent, Diagnostic};
use crate::document::{DocEvent, Document};
use crate::logic_commands as lc;
use crate::selection::Selection;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Connections,
    Bindings,
    Properties,
}

/// Which handler is being edited: its owner, connection and index.
type Selected = (ItemId, ConnectionId, usize);

pub struct ConnectionsView {
    document: Entity<Document>,
    selection: Entity<Selection>,
    tab: Tab,
    selected: Option<Selected>,
    /// The picker list that is open, by key.
    menu: Option<String>,
    fields: HashMap<String, (Entity<TextField>, Subscription)>,
    /// Edit the selected handler as code even when it has a visual form.
    code: bool,
    /// The property a new binding is being made for.
    new_binding: Option<String>,
    /// The code editor for the selected handler, with the body it was last loaded from.
    code_editor: Option<CodeEdit>,
    _subscriptions: Vec<Subscription>,
}

struct CodeEdit {
    handler: Selected,
    editor: Entity<CodeEditor>,
    /// The body stored in the file when the editor was filled or last applied.
    stored: String,
    _edited: Subscription,
}

type OnPick = Box<dyn Fn(&mut ConnectionsView, usize, &mut Context<ConnectionsView>)>;

/// One picker's options and what picking one does.
struct Picker {
    key: String,
    label: String,
    options: Vec<String>,
    on_pick: OnPick,
}

impl ConnectionsView {
    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.subscribe(&document, |this, _, _: &DocEvent, cx| {
                // Fields show the stored text again unless they are being typed in.
                this.fields
                    .retain(|_, (field, _)| field.read(cx).is_dirty());
                cx.notify();
            }),
            cx.observe(&selection, |this, _, cx| {
                this.fields
                    .retain(|key, _| !key.starts_with("b:") && !key.starts_with("p:"));
                this.new_binding = None;
                cx.notify();
            }),
        ];
        Self {
            document,
            selection,
            tab: Tab::Connections,
            selected: None,
            menu: None,
            fields: HashMap::new(),
            code: false,
            new_binding: None,
            code_editor: None,
            _subscriptions: subscriptions,
        }
    }

    /// The code editor for `handler`, filled with `body`. It is kept while the handler
    /// stays selected, and refilled when the stored body changes under it (an undo, say)
    /// unless the user has typed in it.
    fn code_editor_for(
        &mut self,
        handler: Selected,
        body: &str,
        cx: &mut Context<Self>,
    ) -> Entity<CodeEditor> {
        if let Some(edit) = &mut self.code_editor {
            if edit.handler == handler {
                if edit.stored != body {
                    let typed = edit.editor.read(cx).text().trim() != edit.stored.trim();
                    edit.stored = body.to_string();
                    if !typed {
                        let text = body.to_string();
                        edit.editor.update(cx, |e, cx| e.set_text(text, cx));
                    }
                }
                return edit.editor.clone();
            }
        }
        let editor = cx.new(|cx| CodeEditor::new(body.to_string(), cx));
        let edited = cx.subscribe(&editor, |_, editor, event: &CodeEditorEvent, cx| {
            if let CodeEditorEvent::Edited = event {
                editor.update(cx, |e, cx| {
                    e.diagnostic = scene::check_js(e.text()).map(|p| Diagnostic {
                        line: p.line,
                        column: p.column,
                        message: p.message,
                    });
                    cx.notify();
                });
                cx.notify();
            }
        });
        self.code_editor = Some(CodeEdit {
            handler,
            editor: editor.clone(),
            stored: body.to_string(),
            _edited: edited,
        });
        editor
    }

    /// Writes the code editor's text to the selected handler, unless it has a problem.
    pub fn apply_code(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.code_editor else {
            return;
        };
        let text = edit.editor.read(cx).text().to_string();
        if scene::check_js(&text).is_some() {
            return;
        }
        let (owner, id, index) = edit.handler;
        let body = text
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        if let Some(edit) = &mut self.code_editor {
            edit.stored = body.clone();
        }
        lc::edit_connection(
            &self.document,
            owner,
            id,
            "Edit connection code",
            move |c, _| {
                if let Some(h) = c.handlers.get_mut(index) {
                    h.body = body;
                }
            },
            cx,
        );
        cx.notify();
    }

    /// Commits typed but not entered values, such as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        let drafts: Vec<(String, String)> = self
            .fields
            .iter()
            .filter(|(_, (field, _))| field.read(cx).is_dirty())
            .map(|(key, (field, _))| (key.clone(), field.read(cx).text().to_string()))
            .collect();
        for (key, text) in drafts {
            self.commit(&key, &text, cx);
            self.fields.remove(&key);
        }
        let typed_code = self
            .code_editor
            .as_ref()
            .is_some_and(|edit| edit.editor.read(cx).text().trim() != edit.stored.trim());
        if typed_code {
            self.apply_code(cx);
        }
    }

    fn field(
        &mut self,
        key: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some((field, _)) = self.fields.get(key) {
            return field.clone();
        }
        let field = cx.new(|cx| TextField::new(text, window, cx));
        let owned = key.to_string();
        let subscription = cx.subscribe(&field, move |this, _, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            this.commit(&owned, text, cx);
            this.fields.remove(&owned);
            cx.notify();
        });
        self.fields
            .insert(key.to_string(), (field.clone(), subscription));
        field
    }

    fn scene<'a>(&self, cx: &'a Context<Self>) -> &'a SceneDocument {
        self.document.read(cx).scene()
    }

    fn primary(&self, cx: &Context<Self>) -> Option<ItemId> {
        let scene = self.scene(cx);
        self.selection
            .read(cx)
            .primary()
            .filter(|id| scene.contains(*id))
    }

    fn edit_statement(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Statement)) {
        if let Some((owner, id, handler)) = self.selected {
            lc::edit_statement(&self.document, owner, id, handler, edit, cx);
        }
    }

    /// Applies a typed value. Keys say what the field edits.
    fn commit(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        let (prefix, rest) = key.split_once(':').unwrap_or((key, ""));
        match prefix {
            // The selected statement's action (`a`) or else action (`e`).
            "a" | "e" => {
                let otherwise = prefix == "e";
                let field = rest.to_string();
                self.edit_statement(cx, move |s| {
                    let action = if otherwise {
                        match &mut s.otherwise {
                            Some(action) => action,
                            None => return,
                        }
                    } else {
                        &mut s.action
                    };
                    match (action, field.as_str()) {
                        (Action::CallFunction { function, .. }, "fn") => *function = text,
                        (Action::SetProperty { value, .. }, "value") => *value = text,
                        (Action::PrintMessage { message }, "msg") => *message = text,
                        _ => {}
                    }
                });
            }
            // A comparison's left or right side.
            "cmp" => {
                let Some((index, side)) = rest.split_once(':') else {
                    return;
                };
                let Ok(index) = index.parse::<usize>() else {
                    return;
                };
                let side = side.to_string();
                self.edit_statement(cx, move |s| {
                    if let Some(c) = s.condition.get_mut(index) {
                        if side == "left" {
                            c.left = text;
                        } else {
                            c.right = text;
                        }
                    }
                });
            }
            // A binding's expression.
            "b" => {
                if let Some(item) = self.primary(cx) {
                    lc::set_binding(&self.document, item, rest, &text, cx);
                    if self.new_binding.as_deref() == Some(rest) {
                        self.new_binding = None;
                    }
                }
            }
            // A custom property's name or value.
            "p" => {
                let Some(item) = self.primary(cx) else { return };
                let Some((index, what)) = rest.split_once(':') else {
                    return;
                };
                let Ok(index) = index.parse::<usize>() else {
                    return;
                };
                let what = what.to_string();
                lc::set_custom_properties(
                    &self.document,
                    item,
                    "Edit property",
                    move |props| {
                        let Some(p) = props.get_mut(index) else {
                            return;
                        };
                        if what == "name" {
                            if !text.is_empty() {
                                p.name = text;
                            }
                        } else {
                            p.value = (!text.is_empty()).then(|| scene::Expr::new(text));
                        }
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    // Pickers: a button that opens a list.

    fn picker(&self, picker: Picker, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let open = self.menu.as_deref() == Some(picker.key.as_str());
        let key = picker.key.clone();
        let on_pick = std::rc::Rc::new(picker.on_pick);
        let list = open.then(|| {
            let items: Vec<AnyElement> = picker
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| {
                    let on_pick = on_pick.clone();
                    div()
                        .id(SharedString::from(format!("{}-{index}", picker.key)))
                        .px_2()
                        .py(px(2.))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|el| el.bg(theme::selection()))
                        .child(option.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            on_pick(this, index, cx);
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();
            deferred(
                div()
                    .id(SharedString::from(format!("{}-list", picker.key)))
                    .absolute()
                    .top(px(20.))
                    .left_0()
                    .min_w(px(width))
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .py_1()
                    .bg(theme::header_bg())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_sm()
                    .shadow_lg()
                    .text_xs()
                    .text_color(theme::text())
                    .children(items)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    })),
            )
            .with_priority(2)
        });
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id(SharedString::from(picker.key.clone()))
                    .w(px(width))
                    .px_1()
                    .py(px(1.))
                    .rounded_sm()
                    .bg(theme::field_bg())
                    .text_xs()
                    .text_color(theme::text())
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .cursor_pointer()
                    .child(format!("{} ▾", picker.label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = if this.menu.as_deref() == Some(key.as_str()) {
                            None
                        } else {
                            Some(key.clone())
                        };
                        cx.notify();
                    })),
            )
            .children(list)
            .into_any_element()
    }

    /// Item names in tree order, for target pickers.
    fn item_names(&self, cx: &Context<Self>) -> Vec<String> {
        let scene = self.scene(cx);
        scene
            .flatten()
            .into_iter()
            .filter_map(|(id, _)| scene.item(id).map(|i| i.name.clone()))
            .collect()
    }

    fn properties_of(&self, name: &str, cx: &Context<Self>) -> Vec<String> {
        let scene = self.scene(cx);
        scene
            .find_by_name(name)
            .map(|item| lc::item_properties(scene, item.id))
            .unwrap_or_default()
    }

    // The Connections tab.

    fn target_name(&self, target: &ConnectionTarget, cx: &Context<Self>) -> String {
        match target {
            ConnectionTarget::Item(id) => self
                .scene(cx)
                .item(*id)
                .map_or("?".into(), |i| i.name.clone()),
            ConnectionTarget::Expr(text) => text.clone(),
        }
    }

    fn connection_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows: Vec<(ItemId, ConnectionId, usize, String, String, String)> = self
            .scene(cx)
            .connections()
            .into_iter()
            .flat_map(|(owner, c)| {
                let target = self.target_name(&c.target, cx);
                c.handlers
                    .iter()
                    .enumerate()
                    .map(move |(index, h)| {
                        (
                            owner,
                            c.id,
                            index,
                            target.clone(),
                            h.signal.clone(),
                            summary(&h.body),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        if rows.is_empty() {
            return vec![muted(
                "No connections yet. Select an item and press + Connection.",
            )];
        }
        rows.into_iter()
            .map(|(owner, id, index, target, signal, action)| {
                let selected = self.selected == Some((owner, id, index));
                div()
                    .id(SharedString::from(format!("conn-{id}-{index}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .h(theme::ROW_HEIGHT)
                    .text_xs()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme::selection()))
                    .when(!selected, |el| el.hover(|el| el.bg(theme::header_bg())))
                    .child(cell(target, 70.))
                    .child(cell(signal, 90.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(theme::text_muted())
                            .child(action),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("conn-del-{id}-{index}")),
                            "✕",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.selected == Some((owner, id, index)) {
                                this.selected = None;
                            }
                            lc::remove_handler(&this.document, owner, id, index, cx);
                        })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some((owner, id, index));
                        this.code = false;
                        this.fields.clear();
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn connection_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((owner, id, index)) = self.selected else {
            return muted("Select a connection to edit it.");
        };
        let Some((target, handler)) = self
            .scene(cx)
            .item(owner)
            .and_then(|item| item.connections.iter().find(|c| c.id == id))
            .and_then(|c| Some((c.target.clone(), c.handlers.get(index)?.clone())))
        else {
            self.selected = None;
            return muted("Select a connection to edit it.");
        };
        let target_name = self.target_name(&target, cx);
        let target_id = match target {
            ConnectionTarget::Item(id) => Some(id),
            ConnectionTarget::Expr(_) => None,
        };
        let signals = target_id
            .map(|t| lc::item_signals(self.scene(cx), t))
            .unwrap_or_default();
        let names = self.item_names(cx);

        let target_picker = self.picker(
            Picker {
                key: "pick-target".into(),
                label: target_name,
                options: names.clone(),
                on_pick: Box::new(move |this, i, cx| {
                    let Some(new) = this.scene(cx).find_by_name(&names[i]).map(|t| t.id) else {
                        return;
                    };
                    lc::edit_connection(
                        &this.document,
                        owner,
                        id,
                        "Change connection target",
                        |c, _| c.target = ConnectionTarget::Item(new),
                        cx,
                    );
                }),
            },
            110.,
            cx,
        );
        let signal_picker = self.picker(
            Picker {
                key: "pick-signal".into(),
                label: handler.signal.clone(),
                options: signals.clone(),
                on_pick: Box::new(move |this, i, cx| {
                    let signal = signals[i].clone();
                    lc::edit_connection(
                        &this.document,
                        owner,
                        id,
                        "Change signal",
                        |c, _| {
                            if let Some(h) = c.handlers.get_mut(index) {
                                h.signal = signal;
                            }
                        },
                        cx,
                    );
                }),
            },
            130.,
            cx,
        );

        let statement = Statement::parse(&handler.body);
        let mut body: Vec<AnyElement> = vec![row(vec![
            label("Target"),
            target_picker,
            label("Signal"),
            signal_picker,
        ])];
        match statement.filter(|_| !self.code) {
            Some(statement) => {
                for (i, c) in statement.condition.iter().enumerate() {
                    body.push(self.comparison_editor(i, c, window, cx));
                }
                body.push(self.action_editor("a", &statement.action, window, cx));
                let has_condition = !statement.condition.is_empty();
                let mut buttons = vec![small_button("cond-add", "+ Condition", true)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit_statement(cx, |s| {
                            s.condition.push(Comparison {
                                and: true,
                                left: "root.state".into(),
                                compare: Compare::Equal,
                                right: "\"\"".into(),
                            })
                        })
                    }))
                    .into_any_element()];
                if has_condition {
                    buttons.push(
                        small_button(
                            "else-toggle",
                            if statement.otherwise.is_some() {
                                "− Else"
                            } else {
                                "+ Else"
                            },
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.edit_statement(cx, |s| {
                                s.otherwise = match s.otherwise {
                                    Some(_) => None,
                                    None => Some(Action::PrintMessage {
                                        message: "else".into(),
                                    }),
                                }
                            })
                        }))
                        .into_any_element(),
                    );
                }
                buttons.push(
                    small_button("code-toggle", "Edit as code", true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.code = true;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                body.push(row(buttons));
                if let Some(otherwise) = &statement.otherwise {
                    body.push(self.action_editor("e", otherwise, window, cx));
                }
            }
            None => {
                let editor = self.code_editor_for((owner, id, index), &handler.body, cx);
                let (dirty, problem) = {
                    let edit = self.code_editor.as_ref().expect("just made");
                    let text = edit.editor.read(cx).text();
                    (
                        text.trim() != edit.stored.trim(),
                        edit.editor.read(cx).diagnostic.clone(),
                    )
                };
                let mut actions = vec![
                    small_button("code-apply", "Apply", dirty && problem.is_none())
                        .debug_selector(|| "code-apply".into())
                        .on_click(cx.listener(|this, _, _, cx| this.apply_code(cx)))
                        .into_any_element(),
                    small_button("code-revert", "Revert", dirty)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(edit) = &this.code_editor {
                                let stored = edit.stored.clone();
                                edit.editor.update(cx, |e, cx| {
                                    e.set_text(stored, cx);
                                    e.diagnostic = None;
                                });
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ];
                if let Some(problem) = problem {
                    actions.push(
                        div()
                            .text_xs()
                            .text_color(gpui::red())
                            .child(format!("Line {}: {}", problem.line + 1, problem.message))
                            .into_any_element(),
                    );
                }
                body.push(row(actions));
                body.push(
                    div()
                        .id("connection-code")
                        .debug_selector(|| "connection-code".into())
                        .h(px(130.))
                        .w_full()
                        .rounded_sm()
                        .border_1()
                        .border_color(theme::header_bg())
                        .overflow_hidden()
                        .child(editor)
                        .into_any_element(),
                );
                let visual = Statement::parse(&handler.body).is_some();
                body.push(row(vec![
                    muted(if visual {
                        "Apply writes the code to the file."
                    } else {
                        "This handler is code: more than one action, or one the visual editor doesn't offer."
                    }),
                    if visual {
                        small_button("visual-toggle", "Visual editor", true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.code = false;
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        small_button("visual-reset", "Start over visually", true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                lc::edit_connection(
                                    &this.document,
                                    owner,
                                    id,
                                    "Edit connection",
                                    |c, _| {
                                        if let Some(h) = c.handlers.get_mut(index) {
                                            h.body = Action::PrintMessage {
                                                message: h.signal.clone(),
                                            }
                                            .to_js();
                                        }
                                    },
                                    cx,
                                );
                            }))
                            .into_any_element()
                    },
                ]));
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .children(body)
            .into_any_element()
    }

    /// The fields of one action. `prefix` is `a` for the action, `e` for the else action.
    fn action_editor(
        &mut self,
        prefix: &'static str,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let otherwise = prefix == "e";
        let set = move |edit: Box<dyn FnOnce(&mut Action)>| {
            move |s: &mut Statement| {
                let action = if otherwise {
                    match &mut s.otherwise {
                        Some(a) => a,
                        None => return,
                    }
                } else {
                    &mut s.action
                };
                edit(action);
            }
        };
        let root = self
            .scene(cx)
            .item(self.scene(cx).root())
            .map(|i| i.name.clone())
            .unwrap_or_default();
        let kind_picker = self.picker(
            Picker {
                key: format!("{prefix}-kind"),
                label: Action::KINDS[action.kind()].to_string(),
                options: Action::KINDS.iter().map(|s| s.to_string()).collect(),
                on_pick: Box::new(move |this, i, cx| {
                    let root = root.clone();
                    this.edit_statement(
                        cx,
                        set(Box::new(move |a: &mut Action| {
                            if a.kind() != i {
                                *a = Action::of_kind(i, &root);
                            }
                        })),
                    );
                }),
            },
            110.,
            cx,
        );
        let names = self.item_names(cx);
        let item_picker = |this: &Self,
                           key: &str,
                           current: &str,
                           cx: &mut Context<Self>,
                           apply: fn(&mut Action, String)| {
            let names = names.clone();
            this.picker(
                Picker {
                    key: format!("{prefix}-{key}"),
                    label: if current.is_empty() {
                        "item".into()
                    } else {
                        current.to_string()
                    },
                    options: names.clone(),
                    on_pick: Box::new(move |this, i, cx| {
                        let name = names[i].clone();
                        this.edit_statement(
                            cx,
                            set(Box::new(move |a: &mut Action| apply(a, name))),
                        );
                    }),
                },
                90.,
                cx,
            )
        };
        let prop_picker = |this: &Self,
                           key: &str,
                           of: &str,
                           current: &str,
                           cx: &mut Context<Self>,
                           apply: fn(&mut Action, String)| {
            let props = this.properties_of(of, cx);
            this.picker(
                Picker {
                    key: format!("{prefix}-{key}"),
                    label: if current.is_empty() {
                        "property".into()
                    } else {
                        current.to_string()
                    },
                    options: props.clone(),
                    on_pick: Box::new(move |this, i, cx| {
                        let name = props[i].clone();
                        this.edit_statement(
                            cx,
                            set(Box::new(move |a: &mut Action| apply(a, name))),
                        );
                    }),
                },
                100.,
                cx,
            )
        };
        let mut parts = vec![
            label(if otherwise { "Else" } else { "Action" }),
            kind_picker,
        ];
        match action {
            Action::CallFunction { target, function } => {
                parts.push(item_picker(self, "target", target, cx, |a, n| {
                    if let Action::CallFunction { target, .. } = a {
                        *target = n
                    }
                }));
                parts.push(label("."));
                let field = self.field(&format!("{prefix}:fn"), function.clone(), window, cx);
                parts.push(div().w(px(110.)).child(field).into_any_element());
                parts.push(label("()"));
            }
            Action::Assign {
                target,
                property,
                source,
                source_property,
            } => {
                parts.push(item_picker(self, "target", target, cx, |a, n| {
                    if let Action::Assign { target, .. } = a {
                        *target = n
                    }
                }));
                parts.push(prop_picker(self, "prop", target, property, cx, |a, n| {
                    if let Action::Assign { property, .. } = a {
                        *property = n
                    }
                }));
                parts.push(label("="));
                parts.push(item_picker(self, "source", source, cx, |a, n| {
                    if let Action::Assign { source, .. } = a {
                        *source = n
                    }
                }));
                parts.push(prop_picker(
                    self,
                    "source-prop",
                    source,
                    source_property,
                    cx,
                    |a, n| {
                        if let Action::Assign {
                            source_property, ..
                        } = a
                        {
                            *source_property = n
                        }
                    },
                ));
            }
            Action::ChangeState { target, state } => {
                parts.push(item_picker(self, "target", target, cx, |a, n| {
                    if let Action::ChangeState { target, .. } = a {
                        *target = n
                    }
                }));
                let mut states: Vec<String> = vec![String::new()];
                // A StateGroup target lists its own states; anything else the root's.
                let scene = self.scene(cx);
                let group = scene
                    .find_by_name(target)
                    .filter(|item| item.type_name == scene::STATE_GROUP)
                    .map(|item| item.id);
                states.extend(scene.states_in(group).map(|s| s.name.clone()));
                let options = states
                    .iter()
                    .map(|s| {
                        if s.is_empty() {
                            "base state".into()
                        } else {
                            s.clone()
                        }
                    })
                    .collect();
                parts.push(self.picker(
                    Picker {
                        key: format!("{prefix}-state"),
                        label: if state.is_empty() {
                            "base state".into()
                        } else {
                            state.clone()
                        },
                        options,
                        on_pick: Box::new(move |this, i, cx| {
                            let name = states[i].clone();
                            this.edit_statement(
                                cx,
                                set(Box::new(move |a: &mut Action| {
                                    if let Action::ChangeState { state, .. } = a {
                                        *state = name
                                    }
                                })),
                            );
                        }),
                    },
                    110.,
                    cx,
                ));
            }
            Action::SetProperty {
                target,
                property,
                value,
            } => {
                parts.push(item_picker(self, "target", target, cx, |a, n| {
                    if let Action::SetProperty { target, .. } = a {
                        *target = n
                    }
                }));
                parts.push(prop_picker(self, "prop", target, property, cx, |a, n| {
                    if let Action::SetProperty { property, .. } = a {
                        *property = n
                    }
                }));
                parts.push(label("="));
                let field = self.field(&format!("{prefix}:value"), value.clone(), window, cx);
                parts.push(div().w(px(110.)).child(field).into_any_element());
            }
            Action::PrintMessage { message } => {
                let field = self.field(&format!("{prefix}:msg"), message.clone(), window, cx);
                parts.push(div().flex_1().child(field).into_any_element());
            }
        }
        row(parts)
    }

    fn comparison_editor(
        &mut self,
        index: usize,
        c: &Comparison,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let join: AnyElement = if index == 0 {
            label("If")
        } else {
            small_button(
                SharedString::from(format!("join-{index}")),
                if c.and { "AND" } else { "OR" },
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit_statement(cx, |s| {
                    if let Some(c) = s.condition.get_mut(index) {
                        c.and = !c.and;
                    }
                })
            }))
            .into_any_element()
        };
        let left = self.field(&format!("cmp:{index}:left"), c.left.clone(), window, cx);
        let right = self.field(&format!("cmp:{index}:right"), c.right.clone(), window, cx);
        let compare = self.picker(
            Picker {
                key: format!("cmp-{index}"),
                label: c.compare.label().into(),
                options: Compare::ALL.iter().map(|c| c.label().to_string()).collect(),
                on_pick: Box::new(move |this, i, cx| {
                    this.edit_statement(cx, |s| {
                        if let Some(c) = s.condition.get_mut(index) {
                            c.compare = Compare::ALL[i];
                        }
                    })
                }),
            },
            90.,
            cx,
        );
        row(vec![
            join,
            div().w(px(130.)).child(left).into_any_element(),
            compare,
            div().w(px(110.)).child(right).into_any_element(),
            small_button(SharedString::from(format!("cmp-del-{index}")), "✕", true)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_statement(cx, |s| {
                        if index < s.condition.len() {
                            s.condition.remove(index);
                        }
                        if s.condition.is_empty() {
                            s.otherwise = None;
                        }
                    })
                }))
                .into_any_element(),
        ])
    }

    // The Bindings tab.

    fn bindings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.primary(cx) else {
            return muted("Select an item to see its bindings.");
        };
        let state = self.document.read(cx).active_state();
        let scene = self.scene(cx);
        let mut bound: Vec<(String, String, bool)> = Vec::new();
        for name in lc::item_properties(scene, item) {
            let custom = scene.custom_property(item, &name);
            let value = match custom {
                Some(p) => p
                    .value
                    .as_ref()
                    .filter(|v| !is_literal(&v.source))
                    .map(|v| v.source.clone()),
                None => {
                    let key = (item, name.clone());
                    state
                        .and_then(|s| scene.state(s)?.overrides.get(&key).cloned())
                        .or_else(|| scene.item(item)?.props.get(&name).cloned())
                        .and_then(|v| match v {
                            PropValue::Binding(expr) => Some(expr.source),
                            _ => None,
                        })
                }
            };
            if let Some(value) = value {
                bound.push((name, value, true));
            }
        }
        // Bindings the editor keeps as text, such as anchors.
        for (name, expr) in scene.file_bindings(item) {
            if scene.custom_property(item, &name).is_none() {
                bound.push((name, expr, false));
            }
        }
        let unbound: Vec<String> = lc::item_properties(scene, item)
            .into_iter()
            .filter(|p| !bound.iter().any(|(b, ..)| b == p))
            .collect();
        let names = self.item_names(cx);

        let mut rows: Vec<AnyElement> = Vec::new();
        if bound.is_empty() && self.new_binding.is_none() {
            rows.push(muted(
                "No bindings. + Binding binds a property to an expression.",
            ));
        }
        let new = self
            .new_binding
            .clone()
            .map(|prop| (prop, String::new(), true));
        for (prop, expr, editable) in bound.into_iter().chain(new) {
            let mut parts = vec![cell(prop.clone(), 120.)];
            if editable {
                let field = self.field(&format!("b:{prop}"), expr.clone(), window, cx);
                parts.push(div().flex_1().child(field).into_any_element());
                let names = names.clone();
                let target_prop = prop.clone();
                parts.push(self.picker(
                    Picker {
                        key: format!("bind-src-{prop}"),
                        label: "From item".into(),
                        options: names.clone(),
                        on_pick: Box::new(move |this, i, cx| {
                            // Start with the same property of the picked item.
                            let name = names[i].clone();
                            let props = this.properties_of(&name, cx);
                            let src = if props.contains(&target_prop) {
                                target_prop.clone()
                            } else {
                                props.first().cloned().unwrap_or_default()
                            };
                            if let Some(item) = this.primary(cx) {
                                lc::set_binding(
                                    &this.document,
                                    item,
                                    &target_prop,
                                    &format!("{name}.{src}"),
                                    cx,
                                );
                                this.new_binding = None;
                            }
                        }),
                    },
                    90.,
                    cx,
                ));
                let reset_prop = prop.clone();
                parts.push(
                    small_button(SharedString::from(format!("bind-del-{prop}")), "✕", true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.new_binding.as_deref() == Some(reset_prop.as_str()) {
                                this.new_binding = None;
                                cx.notify();
                            } else if let Some(item) = this.primary(cx) {
                                lc::set_binding(&this.document, item, &reset_prop, "", cx);
                            }
                        }))
                        .into_any_element(),
                );
            } else {
                parts.push(
                    div()
                        .flex_1()
                        .text_color(theme::text_muted())
                        .child(format!("{expr}  (kept from the file)"))
                        .into_any_element(),
                );
            }
            rows.push(row(parts));
        }
        rows.push(row(vec![self.picker(
            Picker {
                key: "bind-add".into(),
                label: "+ Binding".into(),
                options: unbound.clone(),
                on_pick: Box::new(move |this, i, cx| {
                    this.new_binding = Some(unbound[i].clone());
                    cx.notify();
                }),
            },
            100.,
            cx,
        )]));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .children(rows)
            .into_any_element()
    }

    // The Properties tab.

    fn properties(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.primary(cx) else {
            return muted("Select an item to see its custom properties.");
        };
        let custom = self
            .scene(cx)
            .item(item)
            .map(|i| i.custom.clone())
            .unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        if custom.is_empty() {
            rows.push(muted("No custom properties. + Property adds one."));
        }
        for (index, p) in custom.iter().enumerate() {
            let name = self.field(&format!("p:{index}:name"), p.name.clone(), window, cx);
            let value = self.field(
                &format!("p:{index}:value"),
                p.value
                    .as_ref()
                    .map(|v| v.source.clone())
                    .unwrap_or_default(),
                window,
                cx,
            );
            let types = CUSTOM_PROPERTY_TYPES;
            let type_picker = self.picker(
                Picker {
                    key: format!("ptype-{index}"),
                    label: format!("{}{}", p.modifiers, p.type_name),
                    options: types.iter().map(|s| s.to_string()).collect(),
                    on_pick: Box::new(move |this, i, cx| {
                        let type_name = types[i].to_string();
                        lc::set_custom_properties(
                            &this.document,
                            item,
                            "Change property type",
                            move |props| {
                                if let Some(p) = props.get_mut(index) {
                                    if p.type_name != type_name {
                                        p.value = default_value(&type_name)
                                            .map(|v| scene::Expr::new(v.to_string()));
                                        p.type_name = type_name;
                                    }
                                }
                            },
                            cx,
                        );
                    }),
                },
                90.,
                cx,
            );
            rows.push(row(vec![
                div().w(px(120.)).child(name).into_any_element(),
                type_picker,
                div().flex_1().child(value).into_any_element(),
                small_button(SharedString::from(format!("prop-del-{index}")), "✕", true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        lc::set_custom_properties(
                            &this.document,
                            item,
                            "Remove property",
                            |props| {
                                if index < props.len() {
                                    props.remove(index);
                                }
                            },
                            cx,
                        );
                        this.fields.retain(|k, _| !k.starts_with("p:"));
                    }))
                    .into_any_element(),
            ]));
        }
        rows.push(row(vec![small_button("prop-add", "+ Property", true)
            .on_click(cx.listener(move |this, _, _, cx| {
                let name = lc::new_property_name(this.scene(cx), item);
                lc::set_custom_properties(
                    &this.document,
                    item,
                    "Add property",
                    |props| props.push(CustomProperty::new(name, "real", Some("0"))),
                    cx,
                );
                this.fields.retain(|k, _| !k.starts_with("p:"));
            }))
            .into_any_element()]));
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .children(rows)
            .into_any_element()
    }
}

fn is_literal(text: &str) -> bool {
    let t = text.trim();
    t.parse::<f64>().is_ok()
        || matches!(t, "true" | "false")
        || (t.starts_with('"')
            && t.ends_with('"')
            && t.len() >= 2
            && !t[1..t.len() - 1].contains('"'))
}

/// A handler body on one line, for the list.
fn summary(body: &str) -> String {
    let one_line = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match Statement::parse(body) {
        Some(s) if s.condition.is_empty() => {
            format!("{}: {}", Action::KINDS[s.action.kind()], one_line)
        }
        _ => one_line,
    }
}

fn label(text: &'static str) -> AnyElement {
    div()
        .flex_none()
        .text_xs()
        .text_color(theme::text_muted())
        .child(text)
        .into_any_element()
}

fn muted(text: &'static str) -> AnyElement {
    div()
        .p_2()
        .text_xs()
        .text_color(theme::text_muted())
        .child(text)
        .into_any_element()
}

fn cell(text: String, width: f32) -> AnyElement {
    div()
        .flex_none()
        .w(px(width))
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(theme::text())
        .child(text)
        .into_any_element()
}

fn row(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_xs()
        .children(children)
        .into_any_element()
}

impl Render for ConnectionsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |id: &'static str, text: &'static str, value: Tab, cx: &mut Context<Self>| {
            let on = self.tab == value;
            div()
                .id(id)
                .px_2()
                .py(px(2.))
                .rounded_sm()
                .cursor_pointer()
                .text_color(if on {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .when(on, |el| el.bg(theme::selection()))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = value;
                    this.menu = None;
                    cx.notify();
                }))
        };
        let primary = self.primary(cx);
        let subject = primary
            .and_then(|id| self.scene(cx).item(id))
            .map(|i| format!("{} ({})", i.name, i.type_name))
            .unwrap_or_else(|| "no item selected".into());
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .child(tab(
                "conn-tab-connections",
                "Connections",
                Tab::Connections,
                cx,
            ))
            .child(tab("conn-tab-bindings", "Bindings", Tab::Bindings, cx))
            .child(tab(
                "conn-tab-properties",
                "Properties",
                Tab::Properties,
                cx,
            ))
            .child(div().flex_1())
            .when(self.tab == Tab::Connections, |el| {
                el.child(
                    small_button("conn-add", "+ Connection", primary.is_some()).on_click(
                        cx.listener(|this, _, _, cx| {
                            let Some(item) = this.primary(cx) else { return };
                            if let Some((owner, id)) = lc::add_connection(&this.document, item, cx)
                            {
                                this.selected = Some((owner, id, 0));
                                this.code = false;
                                this.fields.clear();
                            }
                        }),
                    ),
                )
            })
            .when(self.tab != Tab::Connections, |el| {
                el.child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme::text_muted())
                        .child(subject),
                )
            });
        let body: AnyElement = match self.tab {
            Tab::Connections => {
                let rows = self.connection_rows(cx);
                let editor = self.connection_editor(window, cx);
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("conn-list")
                            .w(px(300.))
                            .flex_none()
                            .overflow_y_scroll()
                            .border_r_1()
                            .border_color(theme::border())
                            .children(rows),
                    )
                    .child(
                        div()
                            .id("conn-editor")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .child(editor),
                    )
                    .into_any_element()
            }
            Tab::Bindings => div()
                .id("bindings")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(self.bindings(window, cx))
                .into_any_element(),
            Tab::Properties => div()
                .id("custom-props")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(self.properties(window, cx))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(toolbar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_name_the_action() {
        assert_eq!(
            summary("root.state = \"big\""),
            "Change State: root.state = \"big\""
        );
        assert_eq!(summary("a.x = 1\nb.y = 2"), "a.x = 1 b.y = 2");
        assert!(is_literal("\"red\"") && is_literal("3") && !is_literal("parent.width"));
    }
}

#[cfg(test)]
mod ui_tests {
    use gpui::{TestAppContext, VisualTestContext};

    use crate::workspace::Workspace;

    #[gpui::test]
    fn handler_code_is_edited_in_a_code_editor_and_checked_before_applying(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Main.qml");
        std::fs::write(
            &file,
            "import QtQuick\n\nItem {\n    id: root\n\n    MouseArea {\n        id: area\n        width: 100\n        height: 100\n    }\n\n    Connections {\n        target: area\n        function onClicked() {\n            console.log(\"a\")\n            console.log(\"b\")\n        }\n    }\n}\n",
        )
        .unwrap();
        cx.update(crate::actions::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |ws, _| ws.document().clone());
        let view = workspace.read_with(cx, |ws, _| ws.connections().clone());
        let (owner, id) = document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let root = scene.item(scene.root()).unwrap();
            (root.id, root.connections[0].id)
        });
        view.update(cx, |view, cx| {
            view.tab = super::Tab::Connections;
            view.selected = Some((owner, id, 0));
            cx.notify();
        });
        // Show the Connections view.
        workspace.update(cx, |ws, cx| {
            ws.show_view(crate::dock::layout::ViewId::Connections, cx)
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("connection-code").is_some(),
            "the code editor shows"
        );
        let editor = view.read_with(cx, |view, _| {
            view.code_editor.as_ref().unwrap().editor.clone()
        });
        assert_eq!(
            editor.read_with(cx, |e, _| e.text().to_string()),
            "console.log(\"a\")\nconsole.log(\"b\")"
        );
        let body = |cx: &mut VisualTestContext| {
            document.read_with(cx, |doc, _| {
                doc.scene().item(owner).unwrap().connections[0].handlers[0]
                    .body
                    .clone()
            })
        };
        // An unclosed bracket is reported and Apply does nothing.
        editor.update_in(cx, |e, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(e, cx), cx);
            e.edit(cx, |b| b.select_all());
        });
        // The editor indents new lines itself.
        cx.simulate_input("if (ok) {\nconsole.log(\"c\"");
        cx.run_until_parked();
        let problem = editor
            .read_with(cx, |e, _| e.diagnostic.clone())
            .expect("a problem");
        assert_eq!(problem.line, 1);
        view.update(cx, |view, cx| view.apply_code(cx));
        assert_eq!(body(cx), "console.log(\"a\")\nconsole.log(\"b\")");
        // Closing it clears the problem; Apply writes the code, as one undo step.
        cx.simulate_input(")\n}");
        cx.run_until_parked();
        assert!(editor.read_with(cx, |e, _| e.diagnostic.is_none()));
        // (The button sits below the short bottom panel of the test window.)
        assert!(cx.debug_bounds("code-apply").is_some());
        view.update(cx, |view, cx| view.apply_code(cx));
        assert_eq!(body(cx), "if (ok) {\n    console.log(\"c\")\n}");
        document.update(cx, |doc, cx| doc.undo(cx));
        cx.run_until_parked();
        assert_eq!(body(cx), "console.log(\"a\")\nconsole.log(\"b\")");
        // The editor follows the undo, since nothing was typed since applying.
        assert_eq!(
            editor.read_with(cx, |e, _| e.text().to_string()),
            "console.log(\"a\")\nconsole.log(\"b\")"
        );
    }
}
