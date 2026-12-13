//! The AI Assistant view: a prompt, a model selector and the conversation with Claude,
//! which reads and changes the project's QML files. Changes to the open file land in the
//! editor as undo steps; every change of a conversation can be reverted at once.

use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, Context, Entity, IntoElement, Render, ScrollHandle, SharedString, Task,
    Window,
};
use scene::{ItemId, Op, SceneDocument};
use serde_json::Value;

use super::small_button;
use crate::assistant::{
    self, AssistantSettings, Conversation, Entry, Next, ToolContext, TransportFactory, MODELS,
};
use crate::document::Document;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

pub struct AssistantView {
    document: Entity<Document>,
    settings: AssistantSettings,
    settings_path: Option<PathBuf>,
    conversation: Conversation,
    factory: TransportFactory,
    prompt: Entity<TextField>,
    key_field: Entity<TextField>,
    /// The run in progress; dropping it stops the run.
    run: Option<Task<()>>,
    scroll: ScrollHandle,
}

impl AssistantView {
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings_path = if cfg!(test) {
            None
        } else {
            AssistantSettings::default_path()
        };
        let settings = AssistantSettings::load(settings_path.as_deref());
        let prompt = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Ask Claude to change the design, then Enter");
            field.set_commit_on_blur(false);
            field
        });
        cx.subscribe(&prompt, |this, _, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            this.send(text.clone(), cx);
        })
        .detach();
        let key_field = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Paste an Anthropic API key, then Enter");
            field.set_commit_on_blur(false);
            field
        });
        cx.subscribe(&key_field, |this, field, event: &TextFieldEvent, cx| {
            let TextFieldEvent::Commit(text) = event;
            this.settings.api_key = text.trim().to_string();
            this.save_settings(cx);
            field.update(cx, |field, cx| field.set_text("", cx));
        })
        .detach();
        Self {
            document,
            settings,
            settings_path,
            conversation: Conversation::default(),
            factory: assistant::http_factory(),
            prompt,
            key_field,
            run: None,
            scroll: ScrollHandle::new(),
        }
    }

    #[cfg(test)]
    pub fn set_transport(&mut self, factory: TransportFactory, key: &str) {
        self.factory = factory;
        self.settings.api_key = key.into();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn entries(&self) -> &[Entry] {
        &self.conversation.entries
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    pub fn has_changes(&self) -> bool {
        !self.conversation.changes.is_empty()
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.settings.save(self.settings_path.as_deref()) {
            self.conversation.entries.push(Entry::Error(format!(
                "Could not save the assistant settings: {err}"
            )));
        }
        cx.notify();
    }

    pub fn set_model(&mut self, model: &str, cx: &mut Context<Self>) {
        self.settings.model = model.to_string();
        self.save_settings(cx);
    }

    /// Sends a prompt and runs Claude's tool calls until it ends its turn.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() || self.run.is_some() {
            return;
        }
        let Some(key) = self.settings.key() else {
            self.conversation.entries.push(Entry::Error(
                "Add an Anthropic API key first: paste one below, or set ANTHROPIC_API_KEY.".into(),
            ));
            cx.notify();
            return;
        };
        self.prompt.update(cx, |field, cx| field.set_text("", cx));
        self.conversation.prompt(&text);
        let transport = (self.factory)(key);
        self.run = Some(cx.spawn(async move |this, cx| loop {
            let Ok(body) = this.update(cx, |this, cx| this.request_body(cx)) else {
                return;
            };
            let sender = transport.clone();
            let response = cx
                .background_executor()
                .spawn(async move { sender.send(&body) })
                .await;
            let next = this
                .update(cx, |this, cx| this.receive(response, cx))
                .unwrap_or(Next::Done);
            if next == Next::Done {
                this.update(cx, |this, cx| {
                    this.run = None;
                    cx.notify();
                })
                .ok();
                return;
            }
        }));
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Stops the run in progress.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.run.take().is_some() {
            self.conversation.stopped();
            cx.notify();
        }
    }

    /// Starts over: forgets the conversation. Changes stay.
    pub fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        self.conversation = Conversation::default();
        cx.notify();
    }

    fn request_body(&self, cx: &Context<Self>) -> Value {
        let doc = self.document.read(cx);
        let root = doc.path().and_then(crate::panels::files::project_root);
        let open = doc.path().map(|path| match &root {
            Some(root) => path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned(),
            None => path.to_string_lossy().into_owned(),
        });
        let root = root.map(|r| r.to_string_lossy().into_owned());
        let system = assistant::system_prompt(root.as_deref(), open.as_deref());
        assistant::request_body(&self.settings.model, &system, &self.conversation.messages)
    }

    fn receive(&mut self, response: Result<Value, String>, cx: &mut Context<Self>) -> Next {
        self.scroll.scroll_to_bottom();
        cx.notify();
        let response = match response {
            Ok(response) => response,
            Err(err) => {
                self.conversation.entries.push(Entry::Error(err));
                self.conversation.settle();
                return Next::Done;
            }
        };
        let doc = self.document.read(cx);
        let path = doc.path().map(|p| p.to_path_buf());
        let root = path.as_deref().and_then(crate::panels::files::project_root);
        let open = Some((
            path.clone()
                .unwrap_or_else(|| PathBuf::from(format!("{}.qml", doc.display_name()))),
            doc.scene().to_qml(),
        ));
        let other_open = doc
            .open_files()
            .into_iter()
            .filter(|f| !f.current)
            .filter_map(|f| f.path)
            .collect();
        let types = doc.scene().types_arc();
        let validate = move |text: &str| {
            SceneDocument::from_qml_with_types(text, types.clone())
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        let mut tools = ToolContext {
            root,
            open,
            other_open,
            validate: &validate,
            open_edit: None,
            changes: Vec::new(),
        };
        let next = self.conversation.handle(response, &mut tools);
        if let Some(text) = tools.open_edit.take() {
            if let Err(err) = self.replace_open_file(&text, "AI Assistant edit", cx) {
                self.conversation.entries.push(Entry::Error(err));
            }
        }
        next
    }

    /// Replaces the open file's content in the editor as one undo step.
    fn replace_open_file(
        &mut self,
        text: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.document.update(cx, |doc, cx| {
            let loaded = SceneDocument::from_qml_with_types(text, doc.scene().types_arc())
                .map_err(|e| e.to_string())?;
            let new_doc = loaded.document;
            let keep: Vec<ItemId> = doc
                .selection()
                .read(cx)
                .items()
                .iter()
                .copied()
                .filter(|id| new_doc.contains(*id))
                .collect();
            doc.transact(label.to_string(), Some(keep), cx, |tx| {
                tx.apply(Op::ReplaceDocument {
                    document: Box::new(new_doc),
                })
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    /// Puts back every file the conversation changed.
    pub fn revert(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        let changes = std::mem::take(&mut self.conversation.changes);
        let path = self.document.read(cx).path().map(|p| p.to_path_buf());
        let (open_text, mut errors) = assistant::revert_files(&changes, path.as_deref());
        if let Some(text) = open_text {
            if let Err(err) = self.replace_open_file(&text, "Revert AI Assistant changes", cx) {
                errors.push(err);
            }
        }
        let count = changes.len();
        self.conversation.entries.push(if errors.is_empty() {
            Entry::Note(format!(
                "Reverted {count} file{}.",
                if count == 1 { "" } else { "s" }
            ))
        } else {
            Entry::Error(format!(
                "Some files could not be reverted: {}",
                errors.join("; ")
            ))
        });
        cx.notify();
    }
}

fn bubble(entry: &Entry, ix: usize) -> impl IntoElement {
    let base = div()
        .id(("assistant-entry", ix))
        .px_2()
        .py_1()
        .rounded_md()
        .text_xs()
        .whitespace_normal();
    match entry {
        Entry::User(text) => base
            .ml(px(24.))
            .bg(theme::selection())
            .text_color(theme::text())
            .child(text.clone()),
        Entry::Claude(text) => base
            .mr(px(12.))
            .bg(theme::header_bg())
            .text_color(theme::text())
            .child(text.clone()),
        Entry::Tool(text, failed) => base
            .py(px(1.))
            .text_color(if *failed {
                gpui::yellow()
            } else {
                theme::text_muted()
            })
            .child(format!("› {text}")),
        Entry::Note(text) => base.text_color(theme::text_muted()).child(text.clone()),
        Entry::Error(text) => base.text_color(gpui::red()).child(text.clone()),
    }
}

impl Render for AssistantView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.run.is_some();
        let has_key = self.settings.key().is_some();
        let from_env = std::env::var("ANTHROPIC_API_KEY").is_ok_and(|k| !k.trim().is_empty());

        let mut models = div().flex().items_center().gap_1();
        for (id, label) in MODELS {
            models = models.child(
                small_button(
                    SharedString::from(format!("assistant-model-{id}")),
                    label,
                    true,
                )
                .when(self.settings.model == id, |b| b.bg(theme::selection()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_model(id, cx))),
            );
        }
        let toolbar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(theme::border())
            .child(models)
            .child(div().flex_1())
            .when(self.has_changes(), |bar| {
                bar.child(
                    small_button("assistant-revert", "Revert Changes", true)
                        .debug_selector(|| "assistant-revert".into())
                        .on_click(cx.listener(|this, _, _, cx| this.revert(cx))),
                )
            })
            .child(
                small_button("assistant-new", "New Chat", !running)
                    .debug_selector(|| "assistant-new".into())
                    .on_click(cx.listener(|this, _, _, cx| this.new_chat(cx))),
            );

        let mut list = div()
            .id("assistant-entries")
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .p_2()
            .overflow_y_scroll();
        if self.conversation.entries.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_normal()
                    .child(
                        "Ask Claude to build or change the UI, for example \"Add a settings \
                         screen with a dark mode switch\". It reads and writes the project's \
                         files; edits to the open file are undo steps, and Revert Changes \
                         puts every file back.",
                    ),
            );
        }
        for (ix, entry) in self.conversation.entries.iter().enumerate() {
            list = list.child(bubble(entry, ix));
        }
        if running {
            list = list.child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{} is working…",
                        assistant::model_label(&self.settings.model)
                    )),
            );
        }

        let key_row = (!has_key || !from_env && !self.settings.api_key.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(theme::border())
                .when(!has_key, |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .whitespace_normal()
                            .child(if crate::platform::IS_WEB {
                                crate::platform::WEB_UNAVAILABLE_AI
                            } else {
                                "The assistant uses the Anthropic API. Paste an API key from \
                                 console.anthropic.com, or set ANTHROPIC_API_KEY before starting."
                            }),
                    )
                    .child(
                        div()
                            .h(theme::ROW_HEIGHT)
                            .text_xs()
                            .child(self.key_field.clone()),
                    )
                })
                .when(has_key, |row| {
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Using the saved API key")
                            .child(
                                small_button("assistant-forget-key", "Forget Key", true).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.settings.api_key.clear();
                                        this.save_settings(cx);
                                    }),
                                ),
                            ),
                    )
                })
        });

        let send = if running {
            small_button("assistant-stop", "Stop", true)
                .debug_selector(|| "assistant-stop".into())
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
        } else {
            small_button("assistant-send", "Send", has_key)
                .debug_selector(|| "assistant-send".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    let text = this.prompt.read(cx).text().to_string();
                    this.send(text, cx);
                }))
        };
        let prompt_row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_1()
                    .h(theme::ROW_HEIGHT)
                    .text_xs()
                    .child(self.prompt.clone()),
            )
            .child(send);

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .text_color(theme::text())
            .child(toolbar)
            .child(list)
            .children(key_row)
            .child(prompt_row)
    }
}
