//! The New Project and New File dialogs: pick a preset or template, name it, and create
//! it on disk, then open it.

use std::path::{Path, PathBuf};

use gpui::{
    div, prelude::*, px, Context, Entity, FocusHandle, FontWeight, IntoElement, PathPromptOptions,
    Render, SharedString, Window,
};

use crate::controls_paint::Style;
use crate::document::Document;
use crate::files;
use crate::panels::small_button;
use crate::templates::{self, CustomPreset, FileTemplate, ProjectPreset, ProjectSpec, QT_VERSIONS};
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
    preset_name: Entity<TextField>,
}

pub struct NewDialog {
    document: Entity<Document>,
    kind: Option<NewKind>,
    /// The preset or template chosen, by index.
    choice: usize,
    fields: Option<Fields>,
    error: Option<String>,
    return_focus: Option<FocusHandle>,
    /// The project's controls style and Qt version (an index into [`QT_VERSIONS`]).
    style: Style,
    qt: usize,
    /// Saved custom presets, listed after the built-in ones.
    custom: Vec<CustomPreset>,
    /// Where custom presets are kept.
    presets_file: Option<PathBuf>,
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
            style: Style::Basic,
            qt: 0,
            custom: Vec::new(),
            presets_file: if cfg!(test) {
                None
            } else {
                templates::custom_presets_path()
            },
        }
    }

    #[cfg(test)]
    pub fn set_presets_file(&mut self, file: PathBuf) {
        self.presets_file = Some(file);
    }

    /// The built-in preset a choice starts from, and the custom preset if it is one.
    fn preset_of(&self, choice: usize) -> (ProjectPreset, Option<&CustomPreset>) {
        match choice.checked_sub(ProjectPreset::ALL.len()) {
            Some(i) => match self.custom.get(i) {
                Some(custom) => (custom.base, Some(custom)),
                None => (ProjectPreset::Empty, None),
            },
            None => (ProjectPreset::ALL[choice], None),
        }
    }

    /// Saves the current settings as a custom preset named in the preset field.
    fn save_preset(&mut self, cx: &mut Context<Self>) {
        let (Some(file), Some(fields)) = (self.presets_file.clone(), &self.fields) else {
            return;
        };
        let text = |field: &Entity<TextField>| field.read(cx).text().trim().to_string();
        let size = |field: &Entity<TextField>| text(field).parse::<u32>().unwrap_or(0);
        let preset = CustomPreset {
            name: text(&fields.preset_name),
            base: self.preset_of(self.choice).0,
            width: size(&fields.width),
            height: size(&fields.height),
            style: self.style.name().to_string(),
            qt_version: QT_VERSIONS[self.qt].to_string(),
        };
        let name = preset.name.clone();
        match templates::save_custom_preset(&file, preset) {
            Ok(presets) => {
                self.custom = presets;
                self.error = None;
                if let Some(i) = self.custom.iter().position(|p| p.name == name) {
                    self.choice = ProjectPreset::ALL.len() + i;
                }
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    /// Deletes the chosen custom preset.
    fn delete_preset(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.presets_file.clone() else {
            return;
        };
        let Some(name) = self.preset_of(self.choice).1.map(|p| p.name.clone()) else {
            return;
        };
        match templates::delete_custom_preset(&file, &name) {
            Ok(presets) => {
                self.custom = presets;
                self.choose(0, cx);
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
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
            preset_name: field(String::new(), window, cx),
        });
        self.style = Style::Basic;
        self.qt = 0;
        self.custom = self
            .presets_file
            .as_deref()
            .map(templates::load_custom_presets)
            .unwrap_or_default();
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
                let (base, custom) = self.preset_of(choice);
                let (w, h) = custom.map_or(base.size(), |c| (c.width, c.height));
                let style = custom.and_then(|c| Style::from_name(&c.style));
                let qt = custom.and_then(|c| QT_VERSIONS.iter().position(|v| *v == c.qt_version));
                let (width, height) = (fields.width.clone(), fields.height.clone());
                width.update(cx, |f, cx| f.set_text(w.to_string(), cx));
                height.update(cx, |f, cx| f.set_text(h.to_string(), cx));
                if let Some(style) = style {
                    self.style = style;
                }
                if let Some(qt) = qt {
                    self.qt = qt;
                }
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
                    preset: self.preset_of(self.choice).0,
                    style: self.style,
                    qt_version: QT_VERSIONS[self.qt].to_string(),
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
        let choices: Vec<(String, String)> = match kind {
            NewKind::Project => ProjectPreset::ALL
                .iter()
                .map(|p| (p.name().to_string(), p.description().to_string()))
                .chain(self.custom.iter().map(|c| {
                    (
                        c.name.clone(),
                        format!(
                            "Your preset: {} at {} × {}, {} style, Qt {}.",
                            c.base.name(),
                            c.width,
                            c.height,
                            c.style,
                            c.qt_version
                        ),
                    )
                }))
                .collect(),
            NewKind::File => FileTemplate::ALL
                .iter()
                .map(|t| (t.name().to_string(), t.description().to_string()))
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
                    .debug_selector(move || format!("new-choice-{ix}"))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(ix == self.choice, |el| el.bg(theme::selection()))
                    .hover(|s| s.bg(theme::header_bg()))
                    .child(name.clone())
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
                    .child(choices[self.choice].1.clone()),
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
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(70.))
                                    .text_color(theme::text_muted())
                                    .child("Style"),
                            )
                            .children(Style::ALL.iter().map(|style| {
                                let style = *style;
                                small_button(
                                    SharedString::from(format!("new-style-{}", style.name())),
                                    style.name(),
                                    true,
                                )
                                .debug_selector(move || format!("new-style-{}", style.name()))
                                .when(style == self.style, |b| {
                                    b.bg(theme::accent()).text_color(gpui::white())
                                })
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.style = style;
                                        cx.notify();
                                    },
                                ))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().w(px(70.)).text_color(theme::text_muted()).child("Qt"))
                            .children(QT_VERSIONS.iter().enumerate().map(|(ix, version)| {
                                small_button(("new-qt", ix), *version, true)
                                    .debug_selector(move || format!("new-qt-{ix}"))
                                    .when(ix == self.qt, |b| {
                                        b.bg(theme::accent()).text_color(gpui::white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.qt = ix;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(labeled("Preset", fields.preset_name.clone()).flex_1())
                            .child(
                                small_button("new-save-preset", "Save Preset", true)
                                    .debug_selector(|| "new-save-preset".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.save_preset(cx))),
                            )
                            .when(self.preset_of(self.choice).1.is_some(), |row| {
                                row.child(
                                    small_button("new-delete-preset", "Delete Preset", true)
                                        .debug_selector(|| "new-delete-preset".into())
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.delete_preset(cx)),
                                        ),
                                )
                            }),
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
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    #[gpui::test]
    fn new_project_takes_a_style_and_qt_version_and_saves_custom_presets(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let presets = dir.path().join("presets.json");
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| crate::workspace::Workspace::new(None, window, cx));
        cx.run_until_parked();
        let dialog = workspace.read_with(cx, |ws, _| ws.new_dialog.clone());
        dialog.update_in(cx, |d, window, cx| {
            d.set_presets_file(presets.clone());
            d.open(NewKind::Project, window, cx);
            let fields = d.fields.as_ref().unwrap();
            let (name, location) = (fields.name.clone(), fields.location.clone());
            name.update(cx, |f, cx| f.set_text("Shop", cx));
            location.update(cx, |f, cx| f.set_text(dir.path().display().to_string(), cx));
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
        click("new-choice-1", cx);
        click("new-style-Material", cx);
        click("new-qt-3", cx);
        // Saved as a preset: it joins the list, and choosing it brings its settings back.
        dialog.update(cx, |d, cx| {
            let field = d.fields.as_ref().unwrap().preset_name.clone();
            field.update(cx, |f, cx| f.set_text("Phone", cx));
        });
        click("new-save-preset", cx);
        let saved = templates::load_custom_presets(&presets);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].base, ProjectPreset::Scroll);
        assert_eq!(
            (saved[0].style.as_str(), saved[0].qt_version.as_str()),
            ("Material", "6.5")
        );
        click("new-choice-0", cx);
        assert_eq!(
            dialog.read_with(cx, |d, _| (d.style, d.qt)),
            (Style::Material, 3)
        );
        click("new-style-Basic", cx);
        click("new-choice-5", cx);
        assert_eq!(
            dialog.read_with(cx, |d, _| (d.style, d.qt)),
            (Style::Material, 3)
        );
        // Create writes the style and the Qt version.
        dialog.update_in(cx, |d, window, cx| d.create(window, cx));
        cx.run_until_parked();
        let project = dir.path().join("Shop");
        let conf = std::fs::read_to_string(project.join("qtquickcontrols2.conf")).unwrap();
        assert_eq!(conf, "[Controls]\nStyle=Material\n");
        let qmlproject = std::fs::read_to_string(project.join("Shop.qmlproject")).unwrap();
        assert!(qmlproject.contains("quickVersion: \"6.5\""), "{qmlproject}");
        assert!(qmlproject.contains("QT_QUICK_CONTROLS_CONF"));
        // The preset can be deleted again.
        dialog.update_in(cx, |d, window, cx| {
            d.open(NewKind::Project, window, cx);
            d.choose(5, cx);
        });
        cx.run_until_parked();
        click("new-delete-preset", cx);
        assert!(templates::load_custom_presets(&presets).is_empty());
    }

    #[test]
    fn free_names_count_up() {
        assert_eq!(free_name("Screen", |_| false), "Screen");
        assert_eq!(
            free_name("Screen", |n| n == "Screen" || n == "Screen1"),
            "Screen2"
        );
    }
}
