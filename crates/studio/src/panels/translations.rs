//! The Translations view: the project's languages, a preview of any language on the
//! canvas, and a table of the open file's strings marked for translation with a field per
//! language. It imports and exports translation JSON, writes Qt `.ts` files, and tests the
//! file, outlining each string on the canvas in green, red (missing) or orange (too wide).

use std::collections::HashMap;
use std::path::Path;

use gpui::{
    div, prelude::*, px, Context, Entity, FontWeight, IntoElement, Render, SharedString,
    Subscription, Window,
};

use super::small_button;
use crate::document::Document;
use crate::render::GpuiMeasure;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;
use crate::translations::{
    report_json, translatables, valid_language, TestResult, Translatable, TranslationStore,
    Translations,
};

pub struct TranslationsView {
    store: Entity<TranslationStore>,
    document: Entity<Document>,
    /// One field per string and language.
    fields: HashMap<(String, String), Entity<TextField>>,
    /// What the fields were made for: the translations and the file's keys.
    fields_for: Option<(Translations, Vec<String>)>,
    new_language: Entity<TextField>,
    /// The last test's results, for the file serial and scene they were made on.
    results: Option<(u64, Vec<(Translatable, TestResult)>)>,
    message: Option<String>,
    _field_subscriptions: Vec<Subscription>,
}

impl TranslationsView {
    pub fn new(
        store: Entity<TranslationStore>,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        let new_language = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("fi, de, pt_BR…");
            field
        });
        Self {
            store,
            document,
            fields: HashMap::new(),
            fields_for: None,
            new_language,
            results: None,
            message: None,
            _field_subscriptions: Vec::new(),
        }
    }

    fn say(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.message = Some(message.into());
        cx.notify();
    }

    /// The keys of the open file's marked strings, each once, in order.
    fn keys(strings: &[Translatable]) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for t in strings {
            if !keys.contains(&t.key) {
                keys.push(t.key.clone());
            }
        }
        keys
    }

    fn ensure_fields(&mut self, keys: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let t = self.store.read(cx).translations().clone();
        if self
            .fields_for
            .as_ref()
            .is_some_and(|(ft, fk)| *ft == t && fk.as_slice() == keys)
        {
            return;
        }
        self.fields.clear();
        self._field_subscriptions.clear();
        for key in keys {
            for language in &t.languages {
                let text = t.get(key, language).unwrap_or_default().to_string();
                let field = cx.new(|cx| TextField::new(text, window, cx));
                let (k, l) = (key.clone(), language.clone());
                self._field_subscriptions.push(cx.subscribe(
                    &field,
                    move |this, _, event: &TextFieldEvent, cx| {
                        let TextFieldEvent::Commit(text) = event;
                        let text = text.to_string();
                        let (k, l) = (k.clone(), l.clone());
                        this.store
                            .update(cx, |store, cx| store.edit(cx, |t| t.set(&k, &l, text)));
                    },
                ));
                self.fields.insert((key.clone(), language.clone()), field);
            }
        }
        self.fields_for = Some((t, keys.to_vec()));
    }

    fn add_language(&mut self, cx: &mut Context<Self>) {
        let name = self.new_language.read(cx).text().trim().to_string();
        if !valid_language(&name) {
            self.say(
                format!("\"{name}\" is not a language code. Use letters, digits, _ or -, such as fi or pt_BR."),
                cx,
            );
            return;
        }
        if self.store.read(cx).translations().languages.contains(&name) {
            self.say(format!("{name} is already a language"), cx);
            return;
        }
        self.store.update(cx, |store, cx| {
            store.edit(cx, |t| {
                t.add_language(&name);
            })
        });
        self.new_language
            .update(cx, |field, cx| field.set_text("", cx));
        self.message = None;
        cx.notify();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                this.update(cx, |this, cx| {
                    let result = this.store.update(cx, |store, cx| store.import(&path, cx));
                    let message = match result {
                        Ok(n) => format!("Imported {n} strings from {}", path.display()),
                        Err(err) => format!("Could not import {}: {err}", path.display()),
                    };
                    this.say(message, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.store.read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        let doc = self.document.read(cx);
        let keys = Self::keys(&translatables(doc.scene()));
        let name = doc.path().and_then(|p| p.file_stem()).map_or_else(
            || "translations".into(),
            |s| s.to_string_lossy().into_owned(),
        );
        let json = self.store.read(cx).translations().to_json(Some(&keys));
        let dir = root.join(crate::translations::FOLDER);
        let _ = std::fs::create_dir_all(&dir);
        let prompt = cx.prompt_for_new_path(&dir, Some(&format!("{name}.json")));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = prompt.await {
                let message = match std::fs::write(&path, json) {
                    Ok(()) => format!("Exported {} strings to {}", keys.len(), path.display()),
                    Err(err) => format!("Could not export: {err}"),
                };
                this.update(cx, |this, cx| this.say(message, cx)).ok();
            }
        })
        .detach();
    }

    fn generate(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let written = store.generate_ts(cx).and_then(|mut files| {
            files.extend(store.generate_qm(cx)?);
            Ok(files)
        });
        let message = match written {
            Ok(files) => format!(
                "Wrote {}",
                files
                    .iter()
                    .filter_map(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Err(err) => format!("Could not write translation files: {err}"),
        };
        self.say(message, cx);
    }

    /// Tests the open file, outlines its strings on the canvas and writes the report.
    fn run_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
            base_dir: None,
        };
        let doc = self.document.read(cx);
        let results = self
            .store
            .read(cx)
            .translations()
            .test(doc.scene(), &measure);
        let report = report_json(doc.scene(), &results);
        let serial = doc.file_serial();
        let report_path = self.store.read(cx).root().and_then(|root| {
            let stem = doc.path()?.file_stem()?.to_string_lossy().into_owned();
            Some(root.join(format!("translation_report_{stem}.json")))
        });
        let marks = results.iter().map(|(t, r)| (t.item, r.color())).collect();
        self.document.update(cx, |doc, cx| doc.set_marks(marks, cx));
        let failed = results
            .iter()
            .filter(|(_, r)| *r != TestResult::Success)
            .count();
        let mut message = format!("{} strings tested, {failed} with problems", results.len());
        if let Some(path) = report_path {
            match std::fs::write(&path, report) {
                Ok(()) => message.push_str(&format!(". Report: {}", path.display())),
                Err(err) => message.push_str(&format!(". Could not write the report: {err}")),
            }
        }
        self.results = Some((serial, results));
        self.say(message, cx);
    }

    fn clear_marks(&mut self, cx: &mut Context<Self>) {
        self.results = None;
        self.document
            .update(cx, |doc, cx| doc.set_marks(HashMap::new(), cx));
        self.message = None;
        cx.notify();
    }
}

impl Render for TranslationsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("translations")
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
                    .child("Save the file in a project to translate it."),
            );
        }
        let t = self.store.read(cx).translations().clone();
        let preview = self.store.read(cx).preview().map(str::to_string);
        let doc = self.document.read(cx);
        let serial = doc.file_serial();
        let strings = translatables(doc.scene());
        let names: HashMap<scene::ItemId, String> = strings
            .iter()
            .filter_map(|s| Some((s.item, doc.scene().item(s.item)?.name.clone())))
            .collect();
        if self.results.as_ref().is_some_and(|(s, _)| *s != serial) {
            self.results = None;
        }
        let keys = Self::keys(&strings);
        self.ensure_fields(&keys, window, cx);

        let row = || {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .min_h(theme::ROW_HEIGHT)
        };
        let label = |text: &'static str| {
            div()
                .text_color(theme::text_muted())
                .w(px(70.))
                .flex_none()
                .child(text)
        };

        let mut languages = row().flex_wrap().child(label("Languages"));
        for language in &t.languages {
            let l = language.clone();
            languages = languages.child(
                div()
                    .flex()
                    .items_center()
                    .px_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(theme::border())
                    .child(language.clone())
                    .child(
                        div()
                            .id(SharedString::from(format!("tr-remove-{language}")))
                            .pl_1()
                            .text_color(theme::text_muted())
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::text()))
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let l = l.clone();
                                this.store.update(cx, |store, cx| {
                                    store.edit(cx, |t| t.remove_language(&l))
                                });
                            })),
                    ),
            );
        }
        languages = languages
            .child(div().w(px(90.)).h(px(18.)).child(self.new_language.clone()))
            .child(
                small_button("tr-add-language", "+ Language", true)
                    .on_click(cx.listener(|this, _, _, cx| this.add_language(cx))),
            );

        let mut previews = row().flex_wrap().child(label("Preview"));
        let choices = std::iter::once(None).chain(t.languages.iter().map(|l| Some(l.clone())));
        for (ix, choice) in choices.enumerate() {
            let text = choice.clone().unwrap_or_else(|| "Source".into());
            previews = previews.child(
                small_button(("tr-preview", ix), text, true)
                    .when(choice == preview, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let choice = choice.clone();
                        this.store
                            .update(cx, |store, cx| store.set_preview(choice, cx));
                    })),
            );
        }

        let has_marks = !self.document.read(cx).marks().is_empty();
        let actions = row()
            .flex_wrap()
            .child(label("Actions"))
            .child(
                small_button("tr-import", "Import JSON…", true)
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
            )
            .child(
                small_button("tr-export", "Export JSON…", true)
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
            )
            .child(
                small_button(
                    "tr-generate",
                    "Generate .ts and .qm",
                    !t.languages.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.generate(cx))),
            )
            .child(
                small_button("tr-test", "Run test", !strings.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.run_test(window, cx))),
            )
            .child(
                small_button("tr-clear", "Clear marks", has_marks)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_marks(cx))),
            );

        let message = self
            .message
            .clone()
            .map(|m| div().px_2().py_1().text_color(theme::text_muted()).child(m));

        // The table: one row per marked string.
        let cell = |w: f32| div().w(px(w)).flex_none().h(px(18.)).overflow_hidden();
        let mut header = row()
            .border_b_1()
            .border_color(theme::border())
            .font_weight(FontWeight::SEMIBOLD)
            .child(cell(150.).child("Source text or id"))
            .child(cell(110.).child("Item"));
        for language in &t.languages {
            header = header.child(cell(130.).child(language.clone()));
        }
        header = header.child(cell(120.).child("Test"));
        let results: HashMap<(scene::ItemId, String), TestResult> = self
            .results
            .as_ref()
            .map(|(_, r)| {
                r.iter()
                    .map(|(t, r)| ((t.item, t.prop.clone()), *r))
                    .collect()
            })
            .unwrap_or_default();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        for s in &strings {
            let mut r = row()
                .child(cell(150.).child(if s.by_id {
                    format!("#{}", s.key)
                } else {
                    s.key.clone()
                }))
                .child(cell(110.).text_color(theme::text_muted()).child(format!(
                    "{}.{}",
                    names.get(&s.item).cloned().unwrap_or_default(),
                    s.prop
                )));
            for language in &t.languages {
                r = r.child(
                    cell(130.)
                        .children(self.fields.get(&(s.key.clone(), language.clone())).cloned()),
                );
            }
            if let Some(result) = results.get(&(s.item, s.prop.clone())) {
                r = r.child(
                    cell(120.)
                        .text_color(crate::color_picker::hsla(result.color()))
                        .child(result.label()),
                );
            }
            rows.push(r.into_any_element());
        }

        let hint = div()
            .px_2()
            .py_1()
            .text_color(theme::text_muted())
            .child(if strings.is_empty() {
                "No strings in this file are marked for translation. Mark a text with ⋯ › Mark for Translation in Properties, or write qsTr(\"…\") in Code."
            } else {
                "A string repeated in several items shares one translation. qsTrId strings show their id with #."
            });

        root.child(languages)
            .child(previews)
            .child(actions)
            .children(message)
            .child(div().pt_1().child(header))
            .children(rows)
            .child(hint)
    }
}
