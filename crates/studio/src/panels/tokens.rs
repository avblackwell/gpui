//! The Design Tokens view: the project's token collections, their modes and variables.
//! Pick a collection, switch its active mode, add, rename and delete modes and variables,
//! and type values per mode. Each change is saved to the project at once.

use std::collections::HashMap;

use gpui::{
    div, prelude::*, px, Context, Entity, ExternalPaths, FontWeight, IntoElement,
    PathPromptOptions, Render, Subscription, Window,
};

use super::small_button;
use crate::design_tokens::{valid_name, TokenKind, TokenSet, TokenStore};
use crate::document::Document;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

/// What a text field edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    CollectionName,
    ModeName,
    VariableName(usize),
    Value(usize, usize),
}

pub struct TokensView {
    store: Entity<TokenStore>,
    document: Entity<Document>,
    /// The collection shown, by index.
    collection: usize,
    fields: HashMap<Key, Entity<TextField>>,
    /// The token set and collection the fields were made for.
    fields_for: Option<(TokenSet, usize)>,
    _field_subscriptions: Vec<Subscription>,
    /// What the last import did.
    message: Option<String>,
}

impl TokensView {
    pub fn new(
        store: Entity<TokenStore>,
        document: Entity<Document>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            document,
            collection: 0,
            fields: HashMap::new(),
            fields_for: None,
            _field_subscriptions: Vec::new(),
            message: None,
        }
    }

    /// Asks for token files exported from Figma and imports them.
    fn pick_import(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                this.update(cx, |this, cx| this.import(&paths, cx)).ok();
            }
        })
        .detach();
    }

    /// Imports Figma variables or DTCG token files: collections with the same name are
    /// replaced, others added.
    pub fn import(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let mut files = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match std::fs::read_to_string(path) {
                Ok(text) => files.push((name, text)),
                Err(err) => {
                    self.message = Some(format!("Could not read {name}: {err}"));
                    cx.notify();
                    return;
                }
            }
        }
        match crate::token_import::read_files(&files) {
            Ok(collections) => {
                let names: Vec<String> = collections.iter().map(|c| c.name.clone()).collect();
                let count: usize = collections.iter().map(|c| c.variables.len()).sum();
                self.edit(cx, |set| set.merge(collections));
                if let Some(first) = names.first() {
                    let set = self.store.read(cx).set();
                    self.collection = set
                        .collections
                        .iter()
                        .position(|c| &c.name == first)
                        .unwrap_or(self.collection);
                }
                self.message = Some(format!(
                    "Imported {count} variable{} into {}.",
                    if count == 1 { "" } else { "s" },
                    names.join(", ")
                ));
            }
            Err(err) => self.message = Some(format!("Could not import: {err}")),
        }
        cx.notify();
    }

    fn report(&self, message: String, cx: &mut Context<Self>) {
        self.document
            .update(cx, |doc, cx| doc.report_error(message, cx));
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut TokenSet)) {
        self.store.update(cx, |store, cx| store.edit(cx, change));
        cx.notify();
    }

    /// Makes a field for every name and value of the shown collection, when the tokens
    /// changed since the fields were made.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let set = self.store.read(cx).set().clone();
        if self.fields_for.as_ref() == Some(&(set.clone(), self.collection)) {
            return;
        }
        self.fields.clear();
        self._field_subscriptions.clear();
        if let Some(c) = set.collections.get(self.collection) {
            let mut texts = vec![
                (Key::CollectionName, c.name.clone()),
                (
                    Key::ModeName,
                    c.modes.get(c.active).cloned().unwrap_or_default(),
                ),
            ];
            for (vi, v) in c.variables.iter().enumerate() {
                texts.push((Key::VariableName(vi), v.name.clone()));
                for mi in 0..c.modes.len() {
                    texts.push((
                        Key::Value(vi, mi),
                        v.values.get(mi).cloned().unwrap_or_default(),
                    ));
                }
            }
            for (key, text) in texts {
                let field = cx.new(|cx| TextField::new(text, window, cx));
                let commit_key = key.clone();
                self._field_subscriptions.push(cx.subscribe(
                    &field,
                    move |this, _, event: &TextFieldEvent, cx| {
                        let TextFieldEvent::Commit(text) = event;
                        this.commit(commit_key.clone(), text.trim().to_string(), cx);
                    },
                ));
                self.fields.insert(key, field);
            }
        }
        self.fields_for = Some((set, self.collection));
    }

    fn commit(&mut self, key: Key, text: String, cx: &mut Context<Self>) {
        let set = self.store.read(cx).set().clone();
        let ci = self.collection;
        let Some(c) = set.collections.get(ci) else {
            return;
        };
        let problem = match &key {
            Key::CollectionName => (!valid_name(&text)
                || set
                    .collections
                    .iter()
                    .enumerate()
                    .any(|(i, o)| i != ci && o.name == text))
            .then(|| format!("\"{text}\" is not a free collection name")),
            Key::ModeName => (!valid_name(&text)
                || c.modes
                    .iter()
                    .enumerate()
                    .any(|(i, m)| i != c.active && *m == text))
            .then(|| format!("\"{text}\" is not a free mode name")),
            Key::VariableName(vi) => (!valid_name(&text)
                || c.variables
                    .iter()
                    .enumerate()
                    .any(|(i, v)| i != *vi && v.name == text))
            .then(|| format!("\"{text}\" is not a free variable name")),
            Key::Value(vi, _) => c
                .variables
                .get(*vi)
                .and_then(|v| set.check_value(v.kind, &text).err()),
        };
        if let Some(problem) = problem {
            self.report(problem, cx);
            // Show the stored text again.
            self.fields_for = None;
            cx.notify();
            return;
        }
        self.edit(cx, |set| {
            let Some(c) = set.collections.get_mut(ci) else {
                return;
            };
            match key {
                Key::CollectionName => c.name = text,
                Key::ModeName => {
                    let active = c.active;
                    c.modes[active] = text;
                }
                Key::VariableName(vi) => c.variables[vi].name = text,
                Key::Value(vi, mi) => {
                    if let Some(value) = c.variables[vi].values.get_mut(mi) {
                        *value = text;
                    }
                }
            }
        });
    }

    fn field(&self, key: Key) -> Option<Entity<TextField>> {
        self.fields.get(&key).cloned()
    }
}

impl Render for TokensView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("tokens")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .bg(theme::panel_bg())
            .text_xs()
            .text_color(theme::text());
        if self.store.read(cx).root().is_none() {
            return root.child(
                div()
                    .p_2()
                    .text_color(theme::text_muted())
                    .child("Save the file in a project to give it design tokens."),
            );
        }
        let set = self.store.read(cx).set().clone();
        self.collection = self.collection.min(set.collections.len().saturating_sub(1));
        self.ensure_fields(window, cx);
        let row = || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .min_h(theme::ROW_HEIGHT)
        };

        // Collections.
        let mut collections = row().flex_wrap().child(
            div()
                .text_color(theme::text_muted())
                .w(px(70.))
                .child("Collection"),
        );
        for (ix, c) in set.collections.iter().enumerate() {
            collections = collections.child(
                small_button(("token-collection", ix), c.name.clone(), true)
                    .when(ix == self.collection, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.collection = ix;
                        cx.notify();
                    })),
            );
        }
        collections = collections
            .child(
                small_button("token-add-collection", "+ Collection", true).on_click(cx.listener(
                    |this, _, _, cx| {
                        let mut added = 0;
                        this.edit(cx, |set| added = set.add_collection());
                        this.collection = added;
                    },
                )),
            )
            .child(
                small_button("token-import", "Import from Figma…", true)
                    .debug_selector(|| "token-import".into())
                    .on_click(cx.listener(|this, _, _, cx| this.pick_import(cx))),
            );
        let root = root
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::header_bg()))
            .on_drop(
                cx.listener(|this, paths: &ExternalPaths, _, cx| this.import(paths.paths(), cx)),
            )
            .children(
                self.message
                    .clone()
                    .map(|m| div().px_2().pt_1().text_color(theme::text_muted()).child(m)),
            );
        let Some(c) = set.collections.get(self.collection).cloned() else {
            return root.child(collections).child(
                div()
                    .p_2()
                    .text_color(theme::text_muted())
                    .child("Add a collection to start. Bind a property to a token from its ⋯ menu in Properties."),
            );
        };
        let ci = self.collection;

        let name_row = row()
            .child(
                div()
                    .text_color(theme::text_muted())
                    .w(px(70.))
                    .child("Name"),
            )
            .child(
                div()
                    .w(px(160.))
                    .h(px(18.))
                    .children(self.field(Key::CollectionName)),
            )
            .child(
                small_button("token-delete-collection", "Delete collection", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |set| {
                            set.collections.remove(ci);
                        });
                        this.collection = ci.saturating_sub(1);
                    }),
                ),
            );

        let mut modes = row().flex_wrap().child(
            div()
                .text_color(theme::text_muted())
                .w(px(70.))
                .child("Mode"),
        );
        for (mi, mode) in c.modes.iter().enumerate() {
            modes = modes.child(
                small_button(("token-mode", mi), mode.clone(), true)
                    .when(mi == c.active, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |set| set.collections[ci].active = mi);
                    })),
            );
        }
        modes = modes
            .child(
                small_button("token-add-mode", "+ Mode", true).on_click(cx.listener(
                    move |this, _, _, cx| this.edit(cx, |set| set.collections[ci].add_mode()),
                )),
            )
            .child(
                div()
                    .w(px(110.))
                    .h(px(18.))
                    .children(self.field(Key::ModeName)),
            )
            .child(
                small_button("token-delete-mode", "Delete mode", c.modes.len() > 1).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |set| {
                            let active = set.collections[ci].active;
                            set.collections[ci].remove_mode(active);
                        })
                    }),
                ),
            );

        // The variables table: name, kind, one value per mode.
        let cell = |w: f32| div().w(px(w)).flex_none().h(px(18.));
        let mut header = row()
            .border_b_1()
            .border_color(theme::border())
            .font_weight(FontWeight::SEMIBOLD)
            .child(cell(120.).child("Variable"))
            .child(cell(50.).child("Type"));
        for (mi, mode) in c.modes.iter().enumerate() {
            header = header.child(cell(120.).child(if mi == c.active {
                format!("{mode} ●")
            } else {
                mode.clone()
            }));
        }
        let paths = set.resolve();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for (vi, v) in c.variables.iter().enumerate() {
            let mut r = row()
                .child(cell(120.).children(self.field(Key::VariableName(vi))))
                .child(
                    cell(50.)
                        .text_color(theme::text_muted())
                        .child(v.kind.label()),
                );
            for mi in 0..c.modes.len() {
                // Colors show a swatch of the value in that mode.
                let swatch = (v.kind == TokenKind::Color).then(|| {
                    let mut single = set.clone();
                    single.collections[ci].active = mi;
                    let path = format!("{}.{}.{}", c.name, v.kind.category(), v.name);
                    let color = single.resolve().get(&path).and_then(|p| match p {
                        scene::PropValue::Color(c) => Some(*c),
                        _ => None,
                    });
                    div()
                        .size(px(12.))
                        .flex_none()
                        .rounded_sm()
                        .border_1()
                        .border_color(theme::border())
                        .when_some(color, |el, c| el.bg(crate::color_picker::hsla(c)))
                });
                r = r.child(
                    div()
                        .w(px(120.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(swatch)
                        .child(
                            div()
                                .flex_1()
                                .h(px(18.))
                                .children(self.field(Key::Value(vi, mi))),
                        ),
                );
            }
            let path = format!("{}.{}.{}", c.name, v.kind.category(), v.name);
            r = r
                .child(
                    div()
                        .id(("token-delete", vi))
                        .px_1()
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::text()))
                        .child("×")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |set| {
                                set.collections[ci].variables.remove(vi);
                            })
                        })),
                )
                .when(!paths.contains_key(&path), |r| {
                    r.child(div().text_color(gpui::red()).child("unresolved"))
                });
            rows.push(r.into_any_element());
        }
        let mut add = row();
        for kind in TokenKind::ALL {
            add = add.child(
                small_button(
                    gpui::SharedString::from(format!("token-add-{}", kind.label())),
                    format!("+ {}", kind.label()),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |set| {
                        set.collections[ci].add_variable(kind);
                    })
                })),
            );
        }
        root.child(collections)
            .child(name_row)
            .child(modes)
            .child(div().pt_1().child(header))
            .children(rows)
            .child(add)
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(theme::text_muted())
                    .child(format!(
                        "Bind with {}.colors.name (⋯ › Bind to Design Token in Properties). A value can also name another variable.",
                        c.name
                    )),
            )
    }
}
