//! The New Project and New File dialogs: pick a preset or template, name it, and create
//! it on disk, then open it.

use std::path::{Path, PathBuf};

use gpui::{
    div, prelude::*, px, Context, Entity, FocusHandle, FontWeight, IntoElement, PathPromptOptions,
    Render, Window,
};

use crate::document::Document;
use crate::files;
use crate::panels::small_button;
use crate::templates::{self, FileTemplate, ProjectPreset, ProjectSpec};
use crate::text_field::TextField;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKind {
    Project,
    File,
}

struct Fields {
    name: Entity<TextField>,
    location: Entity<TextField>,
    width: Entity<TextField>,
    height: Entity<TextField>,
}

pub struct NewDialog {
    document: Entity<Document>,
    kind: Option<NewKind>,
    /// The preset or template chosen, by index.
    choice: usize,
    fields: Option<Fields>,
    error: Option<String>,
    return_focus: Option<FocusHandle>,
}

/// Where new projects go by default: next to the current project, else the home folder.
fn default_location(current: Option<&Path>) -> PathBuf {
    current
        .and_then(crate::panels::files::project_root)
        .filter(|root| crate::panels::files::project_file(root).is_some())
        .and_then(|root| root.parent().map(Path::to_path_buf))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// The first `Base1`, `Base2`, ... that `taken` does not hold.
fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|name| !taken(name))
        .expect("some name is free")
}

impl NewDialog {
    pub fn new(document: Entity<Document>) -> Self {
        Self {
            document,
            kind: None,
            choice: 0,
            fields: None,
            error: None,
            return_focus: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.kind.is_some()
    }

    pub fn open(&mut self, kind: NewKind, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.document.read(cx).path().map(Path::to_path_buf);
        let location = default_location(current.as_deref());
        let field = |text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(text, window, cx))
        };
        let name = match kind {
            NewKind::Project => free_name("UntitledProject", |n| location.join(n).exists()),
            NewKind::File => self.file_name_for(0, cx),
        };
        let (w, h) = ProjectPreset::ALL[0].size();
        self.fields = Some(Fields {
            name: field(name, window, cx),
            location: field(location.display().to_string(), window, cx),
            width: field(w.to_string(), window, cx),
            height: field(h.to_string(), window, cx),
        });
        self.choice = 0;
        self.error = None;
        self.return_focus = window.focused(cx);
        self.kind = Some(kind);
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        self.kind = None;
        self.fields = None;
        cx.notify();
    }

    fn folder_for_files(&self, cx: &gpui::App) -> PathBuf {
        templates::new_file_folder(self.document.read(cx).path())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default()
    }

    fn file_name_for(&self, choice: usize, cx: &gpui::App) -> String {
        let template = FileTemplate::ALL[choice];
        let folder = self.folder_for_files(cx);
        free_name(template.default_name(), |n| {
            folder.join(template.file_name(n)).exists()
        })
    }

    fn choose(&mut self, choice: usize, cx: &mut Context<Self>) {
        self.choice = choice;
        let Some(fields) = &self.fields else { return };
        match self.kind {
            Some(NewKind::Project) => {
                let (w, h) = ProjectPreset::ALL[choice].size();
                let (width, height) = (fields.width.clone(), fields.height.clone());
                width.update(cx, |f, cx| f.set_text(w.to_string(), cx));
                height.update(cx, |f, cx| f.set_text(h.to_string(), cx));
            }
            Some(NewKind::File) => {
                let name = self.file_name_for(choice, cx);
                let field = fields.name.clone();
                field.update(cx, |f, cx| f.set_text(name, cx));
            }
            None => {}
        }
        cx.notify();
    }

    fn browse(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| {
                        if let Some(fields) = &this.fields {
                            let field = fields.location.clone();
                            field.update(cx, |f, cx| f.set_text(path.display().to_string(), cx));
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(kind), Some(fields)) = (self.kind, &self.fields) else {
            return;
        };
        let text = |field: &Entity<TextField>| field.read(cx).text().trim().to_string();
        let name = text(&fields.name);
        let result = match kind {
            NewKind::Project => {
                let size = |field: &Entity<TextField>| text(field).parse::<u32>().unwrap_or(0);
                let spec = ProjectSpec {
                    name,
                    location: PathBuf::from(text(&fields.location)),
                    width: size(&fields.width),
                    height: size(&fields.height),
                    preset: ProjectPreset::ALL[self.choice],
                };
                templates::create_project(&spec).map(Some)
            }
            NewKind::File => {
                let template = FileTemplate::ALL[self.choice];
                let folder = self.folder_for_files(cx);
                templates::create_file(template, &name, &folder).map(|path| {
                    if template.opens() {
                        Some(path)
                    } else {
                        let message = format!("Created {}", path.display());
                        self.document
                            .update(cx, |doc, cx| doc.report_error(message, cx));
                        None
                    }
                })
            }
        };
        match result {
            Ok(open) => {
                self.close(window, cx);
                if let Some(path) = open {
                    files::open_path(self.document.clone(), path, cx).detach();
                }
            }
            Err(message) => {
                self.error = Some(message);
                cx.notify();
            }
        }
    }
}

fn labeled(label: &'static str, field: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(70.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(div().flex_1().h(px(20.)).child(field))
}

impl Render for NewDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (Some(kind), Some(fields)) = (self.kind, &self.fields) else {
            return div().into_any_element();
        };
        let choices: Vec<(&'static str, &'static str)> = match kind {
            NewKind::Project => ProjectPreset::ALL
                .iter()
                .map(|p| (p.name(), p.description()))
                .collect(),
            NewKind::File => FileTemplate::ALL
                .iter()
                .map(|t| (t.name(), t.description()))
                .collect(),
        };
        let list = div()
            .flex()
            .flex_col()
            .w(px(170.))
            .flex_none()
            .gap_px()
            .children(choices.iter().enumerate().map(|(ix, (name, _))| {
                div()
                    .id(("new-choice", ix))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(ix == self.choice, |el| el.bg(theme::selection()))
                    .hover(|s| s.bg(theme::header_bg()))
                    .child(*name)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(ix, cx)))
            }));
        let mut form = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(choices[self.choice].1),
            )
            .child(labeled("Name", fields.name.clone()));
        match kind {
            NewKind::Project => {
                form = form
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(labeled("Create in", fields.location.clone()).flex_1())
                            .child(
                                small_button("new-browse", "Browse…", true)
                                    .on_click(cx.listener(|this, _, _, cx| this.browse(cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(labeled("Width", fields.width.clone()).w(px(150.)))
                            .child(labeled("Height", fields.height.clone()).w(px(150.))),
                    );
            }
            NewKind::File => {
                let folder = self.folder_for_files(cx);
                let template = FileTemplate::ALL[self.choice];
                let name = fields.name.read(cx).text().trim().to_string();
                form = form.child(div().text_color(theme::text_muted()).child(format!(
                    "Creates {}",
                    folder.join(template.file_name(&name)).display()
                )));
            }
        }
        let title = match kind {
            NewKind::Project => "New Project",
            NewKind::File => "New File",
        };
        let dialog = div()
            .id("new-dialog")
            .w(px(620.))
            .flex()
            .flex_col()
            .gap_3()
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
                    .child(title),
            )
            .child(div().flex().gap_3().child(list).child(form))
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
                        small_button("new-cancel", "Cancel", true)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        small_button("new-create", "Create", true)
                            .bg(theme::accent())
                            .text_color(gpui::white())
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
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
    fn free_names_count_up() {
        assert_eq!(free_name("Screen", |_| false), "Screen");
        assert_eq!(
            free_name("Screen", |n| n == "Screen" || n == "Screen1"),
            "Screen2"
        );
    }
}
