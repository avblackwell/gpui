//! The file views: Projects (the open file's project as a tree), File System (any folder,
//! one level at a time) and Open Documents (the files open for editing). Clicking a QML
//! file opens it, or edits it if it is already open.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{div, prelude::*, px, Context, Entity, IntoElement, Render, SharedString, Window};

use super::small_button;
use crate::document::Document;
use crate::files;
use crate::theme;

/// The extension of a Qt Design Studio project file.
pub const PROJECT_EXTENSION: &str = "qmlproject";

/// The folder of the project `file` belongs to: the nearest folder up to four levels above
/// it that holds a `.qmlproject` file, else the file's own folder.
pub fn project_root(file: &Path) -> Option<PathBuf> {
    let folder = file.parent()?;
    folder
        .ancestors()
        .take(5)
        .find(|dir| project_file(dir).is_some())
        .unwrap_or(folder)
        .to_path_buf()
        .into()
}

/// The `.qmlproject` file in `dir`, if any.
pub fn project_file(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_file() && p.extension().is_some_and(|e| e == PROJECT_EXTENSION))
}

/// A folder's entries, folders first, each sorted by name. Hidden entries and build
/// folders are left out.
pub fn list_dir(dir: &Path) -> Vec<(PathBuf, bool)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(PathBuf, bool)> = read
        .flatten()
        .map(|e| {
            let path = e.path();
            let is_dir = path.is_dir();
            (path, is_dir)
        })
        .filter(|(path, is_dir)| {
            let name = file_name(path);
            !name.starts_with('.') && !(*is_dir && name.starts_with("build"))
        })
        .collect();
    entries.sort_by(|a, b| {
        b.1.cmp(&a.1).then_with(|| {
            file_name(&a.0)
                .to_lowercase()
                .cmp(&file_name(&b.0).to_lowercase())
        })
    });
    entries
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Whether the editor opens `path`.
pub fn is_scene_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == scene::FILE_EXTENSION)
}

/// One row of a file list.
fn file_row(
    id: impl Into<gpui::ElementId>,
    depth: usize,
    icon: &'static str,
    name: String,
    opens: bool,
    current: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .h(theme::ROW_HEIGHT)
        .pl(px(8. + depth as f32 * 14.))
        .pr_2()
        .text_xs()
        .whitespace_nowrap()
        .text_color(if opens || icon == "▸" || icon == "▾" {
            theme::text()
        } else {
            theme::text_muted()
        })
        .when(current, |row| row.bg(theme::selection()))
        .cursor_pointer()
        .hover(|s| s.bg(theme::header_bg()))
        .child(div().w(px(12.)).flex_none().child(icon))
        .child(name)
}

fn icon_for(path: &Path, is_dir: bool, expanded: bool) -> &'static str {
    if is_dir {
        return if expanded { "▾" } else { "▸" };
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("qml") => "◇",
        Some("qmlproject") => "◆",
        Some("js" | "mjs") => "ƒ",
        Some("png" | "jpg" | "jpeg" | "svg" | "gif" | "webp" | "bmp") => "▣",
        Some("ttf" | "otf") => "A",
        _ => "·",
    }
}

fn note(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(theme::text_muted())
        .child(text.into())
}

/// The open file's project as a tree.
pub struct ProjectsView {
    document: Entity<Document>,
    /// Folders shown open, besides the root.
    expanded: HashSet<PathBuf>,
}

impl ProjectsView {
    pub fn new(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self {
            document,
            expanded: HashSet::new(),
        }
    }

    fn rows(
        &self,
        dir: &Path,
        depth: usize,
        current: Option<&Path>,
        rows: &mut Vec<(PathBuf, bool, usize, bool)>,
    ) {
        for (path, is_dir) in list_dir(dir) {
            let is_current = current == Some(path.as_path());
            let open = is_dir && self.expanded.contains(&path);
            rows.push((path.clone(), is_dir, depth, is_current));
            if open && rows.len() < 2000 {
                self.rows(&path, depth + 1, current, rows);
            }
        }
    }
}

impl Render for ProjectsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().flex().flex_col().size_full().bg(theme::panel_bg());
        let current = self.document.read(cx).path().map(Path::to_path_buf);
        let Some(project) = current.as_deref().and_then(project_root) else {
            return root.child(note("Open or save a file to see its project"));
        };
        // Folders holding the current file start open.
        if let Some(file) = &current {
            for dir in file.ancestors().skip(1) {
                if dir == project || !dir.starts_with(&project) {
                    break;
                }
                self.expanded.insert(dir.to_path_buf());
            }
        }
        let title = project_file(&project)
            .map(|p| file_name(&p))
            .unwrap_or_else(|| file_name(&project));
        let mut rows = Vec::new();
        self.rows(&project, 0, current.as_deref(), &mut rows);
        let elements: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(ix, (path, is_dir, depth, is_current))| {
                let expanded = self.expanded.contains(&path);
                let opens = is_scene_file(&path);
                file_row(
                    ("project-file", ix),
                    depth,
                    icon_for(&path, is_dir, expanded),
                    file_name(&path),
                    opens,
                    is_current,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_dir {
                        if !this.expanded.remove(&path) {
                            this.expanded.insert(path.clone());
                        }
                        cx.notify();
                    } else if opens {
                        files::open_path(this.document.clone(), path.clone(), cx).detach();
                    }
                }))
                .into_any_element()
            })
            .collect();
        root.child(
            div()
                .flex()
                .items_center()
                .h(theme::ROW_HEIGHT)
                .px_2()
                .text_xs()
                .text_color(theme::text())
                .border_b_1()
                .border_color(theme::border())
                .child(title),
        )
        .child(
            div()
                .id("projects-list")
                .flex_1()
                .overflow_y_scroll()
                .children(elements),
        )
    }
}

/// Any folder's files, one level at a time.
pub struct FileSystemView {
    document: Entity<Document>,
    /// The folder shown; `None` follows the open file's folder.
    dir: Option<PathBuf>,
}

impl FileSystemView {
    pub fn new(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self {
            document,
            dir: None,
        }
    }

    fn shown_dir(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.dir.clone().or_else(|| {
            self.document
                .read(cx)
                .path()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .or_else(|| std::env::current_dir().ok())
        })
    }
}

impl Render for FileSystemView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().flex().flex_col().size_full().bg(theme::panel_bg());
        let Some(dir) = self.shown_dir(cx) else {
            return root.child(note("No folder"));
        };
        let current = self.document.read(cx).path().map(Path::to_path_buf);
        let parent = dir.parent().map(Path::to_path_buf);
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .h(theme::ROW_HEIGHT)
            .px_2()
            .text_xs()
            .border_b_1()
            .border_color(theme::border())
            .child(
                small_button("fs-up", "↑", parent.is_some()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(parent) = parent.clone() {
                            this.dir = Some(parent);
                            cx.notify();
                        }
                    },
                )),
            )
            .child(
                small_button("fs-home", "File's folder", self.dir.is_some()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.dir = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(theme::text_muted())
                    .child(dir.display().to_string()),
            );
        let rows: Vec<_> = list_dir(&dir)
            .into_iter()
            .enumerate()
            .map(|(ix, (path, is_dir))| {
                let opens = is_scene_file(&path);
                let is_current = current.as_deref() == Some(path.as_path());
                file_row(
                    ("fs-file", ix),
                    0,
                    icon_for(&path, is_dir, false),
                    file_name(&path),
                    opens,
                    is_current,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_dir {
                        this.dir = Some(path.clone());
                        cx.notify();
                    } else if opens {
                        files::open_path(this.document.clone(), path.clone(), cx).detach();
                    }
                }))
                .into_any_element()
            })
            .collect();
        root.child(header).child(
            div()
                .id("fs-list")
                .flex_1()
                .overflow_y_scroll()
                .children(rows),
        )
    }
}

/// The files open for editing.
pub struct OpenDocumentsView {
    document: Entity<Document>,
}

impl OpenDocumentsView {
    pub fn new(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |_, _, cx| cx.notify()).detach();
        Self { document }
    }
}

impl Render for OpenDocumentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.document.read(cx).open_files();
        let rows: Vec<_> = open
            .into_iter()
            .enumerate()
            .map(|(ix, file)| {
                let folder = file
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                div()
                    .id(("open-document", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(theme::ROW_HEIGHT)
                    .px_2()
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(theme::text())
                    .when(file.current, |row| row.bg(theme::selection()))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::header_bg()))
                    .child(div().flex_none().child(format!(
                        "{}{}",
                        file.name,
                        if file.dirty { " ●" } else { "" }
                    )))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_color(theme::text_muted())
                            .child(folder),
                    )
                    .child(
                        div()
                            .id(("close-document", ix))
                            .px_1()
                            .rounded_sm()
                            .text_color(theme::text_muted())
                            .hover(|s| s.text_color(theme::text()).bg(theme::panel_bg()))
                            .child("×")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                files::close(this.document.clone(), Some(ix), window, cx).detach();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.document.update(cx, |doc, cx| doc.switch_to(ix, cx));
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .id("open-documents")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .bg(theme::panel_bg())
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_are_found_above_the_file_and_listings_skip_hidden_entries() {
        let dir = std::env::temp_dir().join(format!("studio-projects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/images")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("build-debug")).unwrap();
        std::fs::write(dir.join("App.qmlproject"), "").unwrap();
        std::fs::write(dir.join("content/Screen01.ui.qml"), "").unwrap();
        std::fs::write(dir.join("b.txt"), "").unwrap();

        let screen = dir.join("content/Screen01.ui.qml");
        assert_eq!(project_root(&screen), Some(dir.clone()));
        assert_eq!(project_file(&dir), Some(dir.join("App.qmlproject")));
        let names: Vec<String> = list_dir(&dir).iter().map(|(p, _)| file_name(p)).collect();
        assert_eq!(names, ["content", "App.qmlproject", "b.txt"]);
        assert!(is_scene_file(&screen));

        // Without a project file, the file's own folder is the project.
        std::fs::remove_file(dir.join("App.qmlproject")).unwrap();
        assert_eq!(project_root(&screen), Some(dir.join("content")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
