//! New, open, close, save and save as, including the "save changes?" prompt. Several
//! files can be open; new and open add one and edit it, close asks before dropping one.
//!
//! Each flow runs as a task on the window, because it waits on dialogs and file I/O.
//! Files are read and parsed, and written, on the background executor; the scene is
//! serialized on the main thread so the text matches the document at that moment.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    App, AppContext as _, AsyncWindowContext, Entity, PathPromptOptions, PromptLevel, Task, Window,
};
use scene::{Item, PropValue, SceneDocument, FILE_EXTENSION};

use crate::document::Document;

/// What a new document starts with: one 640 × 480 white rectangle.
pub fn blank_scene() -> SceneDocument {
    let root = Item::new("Rectangle", "root")
        .with_prop("width", PropValue::Number(640.))
        .with_prop("height", PropValue::Number(480.));
    SceneDocument::with_types(std::sync::Arc::new(scene::TypeRegistry::builtin()), root)
}

/// Adds the scene extension when the chosen name has none, so `login` saves as
/// `login.qml`.
fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some() {
        return path;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(FILE_EXTENSION);
    path.with_file_name(name)
}

/// Writes `text` to a temporary file next to `path`, then renames it over `path`, so a
/// failed or interrupted save never leaves a half-written scene behind.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Saves the document, asking for a path first when it has none or `save_as` is set.
/// Resolves to whether it was saved; `false` if the dialog was cancelled or writing failed
/// (the error is shown in the status bar).
pub fn save(
    document: Entity<Document>,
    save_as: bool,
    window: &mut Window,
    cx: &mut App,
) -> Task<bool> {
    window.spawn(cx, async move |cx| save_in(document, save_as, cx).await)
}

async fn save_in(document: Entity<Document>, save_as: bool, cx: &mut AsyncWindowContext) -> bool {
    // The browser has no save dialog or disk: the file is downloaded instead.
    if cfg!(target_family = "wasm") {
        #[cfg(target_family = "wasm")]
        return crate::web_files::save(document, cx).await;
    }
    let current = document.read_with(cx, |doc, _| doc.path().map(Path::to_path_buf));
    let path = match current {
        Some(path) if !save_as => path,
        _ => {
            let (directory, suggested) = document.read_with(cx, |doc, _| {
                let directory = doc
                    .path()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_default();
                let suggested = match doc.path() {
                    Some(_) => doc.display_name(),
                    None => {
                        let root = doc.scene().root();
                        let name = &doc.scene().item(root).expect("root exists").name;
                        format!("{name}.{FILE_EXTENSION}")
                    }
                };
                (directory, suggested)
            });
            let Ok(prompt) =
                cx.update(|_, cx| cx.prompt_for_new_path(&directory, Some(&suggested)))
            else {
                return false;
            };
            match prompt.await {
                Ok(Ok(Some(path))) => with_extension(path),
                Ok(Ok(None)) | Err(_) => return false,
                Ok(Err(err)) => {
                    report(
                        &document,
                        format!("Could not open the save dialog: {err}"),
                        cx,
                    );
                    return false;
                }
            }
        }
    };

    let (text, position) = document.update(cx, |doc, cx| doc.serialize(cx));
    let target = path.clone();
    let written = cx
        .background_spawn(async move { write_atomically(&target, &text) })
        .await;
    match written {
        Ok(()) => {
            document.update(cx, |doc, cx| doc.mark_saved(path, position, cx));
            true
        }
        Err(err) => {
            report(
                &document,
                format!("Could not save {}: {err}", path.display()),
                cx,
            );
            false
        }
    }
}

/// When the document has unsaved changes, asks whether to save them first. Resolves to
/// whether it is fine to go on and drop the current document: `true` after saving or
/// choosing "Don't Save", `false` on cancel or a failed save.
pub fn confirm_discard(
    document: Entity<Document>,
    window: &mut Window,
    cx: &mut App,
) -> Task<bool> {
    let (dirty, name) = {
        let doc = document.read(cx);
        (doc.is_dirty(), doc.display_name())
    };
    if !dirty {
        return Task::ready(true);
    }
    window.spawn(cx, async move |cx| {
        let answer = cx.prompt(
            PromptLevel::Warning,
            &format!("Save changes to {name}?"),
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
        );
        match answer.await {
            Ok(0) => save_in(document, false, cx).await,
            Ok(1) => true,
            _ => false,
        }
    })
}

/// Asks for each open file with unsaved changes, in turn, whether to save it. Resolves to
/// whether it is fine to drop them all; `false` as soon as one is cancelled.
pub fn confirm_discard_all(
    document: Entity<Document>,
    window: &mut Window,
    cx: &mut App,
) -> Task<bool> {
    window.spawn(cx, async move |cx| {
        // "Don't Save" leaves a file dirty, so go by index past the ones answered.
        let mut answered: Option<usize> = None;
        loop {
            let next = document.read_with(cx, |doc, _| {
                doc.dirty_files()
                    .into_iter()
                    .find(|i| answered.is_none_or(|a| *i > a))
            });
            let Some(index) = next else { return true };
            document.update(cx, |doc, cx| doc.switch_to(index, cx));
            let Ok(confirm) = cx.update(|window, cx| confirm_discard(document.clone(), window, cx))
            else {
                return false;
            };
            if !confirm.await {
                return false;
            }
            answered = Some(index);
        }
    })
}

/// Closes open file `index` (the current one if `None`), first offering to save it.
pub fn close(
    document: Entity<Document>,
    index: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) -> Task<()> {
    if let Some(index) = index {
        document.update(cx, |doc, cx| doc.switch_to(index, cx));
    }
    let confirm = confirm_discard(document.clone(), window, cx);
    window.spawn(cx, async move |cx| {
        if confirm.await {
            document.update(cx, |doc, cx| doc.close_current(blank_scene(), cx));
        }
    })
}

/// Asks for a scene file and opens it next to the files already open.
pub fn open(document: Entity<Document>, window: &mut Window, cx: &mut App) -> Task<()> {
    #[cfg(target_family = "wasm")]
    return window.spawn(cx, async move |cx| {
        crate::web_files::open(document, cx).await
    });
    #[cfg(not(target_family = "wasm"))]
    window.spawn(cx, async move |cx| {
        let Ok(prompt) = cx.update(|_, cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Open".into()),
            })
        }) else {
            return;
        };
        let path = match prompt.await {
            Ok(Ok(Some(paths))) => paths.into_iter().next(),
            Ok(Err(err)) => {
                report(
                    &document,
                    format!("Could not open the file dialog: {err}"),
                    cx,
                );
                None
            }
            _ => None,
        };
        if let Some(path) = path {
            let task = cx.update(|_, cx| open_path(document, path, cx));
            if let Ok(task) = task {
                task.await;
            }
        }
    })
}

/// Reads and opens `path`, or edits it if it is already open. A file that cannot be read
/// or is not a valid scene leaves the open files as they are and shows why.
pub fn open_path(document: Entity<Document>, path: PathBuf, cx: &mut App) -> Task<()> {
    // A project opens on its main screen.
    let path = if path.extension().is_some_and(|e| e == "qmlproject") {
        match crate::templates::project_main_file(&path) {
            Some(main) => main,
            None => {
                let message = format!("{} names no main file", path.display());
                document.update(cx, |doc, cx| doc.report_error(message, cx));
                return Task::ready(());
            }
        }
    } else {
        path
    };
    if let Some(index) = document.read(cx).find_open(&path) {
        document.update(cx, |doc, cx| doc.switch_to(index, cx));
        return Task::ready(());
    }
    let target = path.clone();
    let load = cx.background_spawn(async move {
        let text = std::fs::read_to_string(&target).map_err(|err| err.to_string())?;
        SceneDocument::from_qml_with_types(&text, std::sync::Arc::new(file_types(&target)))
            .map_err(|err| err.to_string())
    });
    cx.spawn(async move |cx| match load.await {
        Ok(loaded) => document.update(cx, |doc, cx| {
            doc.set_load_warnings(path.clone(), loaded.warnings.clone());
            doc.open_scene(loaded.document, Some(path), cx);
            // Content kept as text still saves; say so, since it is not editable.
            if !loaded.warnings.is_empty() {
                doc.report_error(loaded.warnings.join(" "), cx);
            }
        }),
        Err(err) => document.update(cx, |doc, cx| {
            doc.report_error(format!("Could not open {}: {err}", path.display()), cx)
        }),
    })
}

/// The types a file at `path` can use: the built-in ones, the components in its folder
/// and those of the project modules it imports.
pub fn file_types(path: &Path) -> scene::TypeRegistry {
    scene::components::file_types(path, &scene::TypeRegistry::builtin())
}

/// Asks for a Qt Bridge export (`.qtbridge`, or its `.metadata` file) and imports it into
/// the open file's folder, merging with an earlier import. Logs what changed to Output and
/// opens the first imported screen.
pub fn import_design(
    document: Entity<Document>,
    output: Entity<crate::output::OutputLog>,
    window: &mut Window,
    cx: &mut App,
) -> Task<()> {
    let Some(project) = document
        .read(cx)
        .path()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        document.update(cx, |doc, cx| {
            doc.report_error(
                "Save the file first: the design is imported into its folder.",
                cx,
            )
        });
        return Task::ready(());
    };
    window.spawn(cx, async move |cx| {
        let Ok(prompt) = cx.update(|_, cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import".into()),
            })
        }) else {
            return;
        };
        let Ok(Ok(Some(paths))) = prompt.await else {
            return;
        };
        let Some(package) = paths.into_iter().next() else {
            return;
        };
        let target = project.clone();
        let result = cx
            .background_spawn(async move {
                let package = crate::bridge_import::read_package(&package)?;
                crate::bridge_import::import(&package, &target)
            })
            .await;
        let _ = cx.update(|_, cx| match result {
            Ok(report) => {
                output.update(cx, |log, cx| {
                    log.push(crate::output::Source::Editor, false, report.summary(), cx)
                });
                if let Some(first) = report.files.first() {
                    open_path(document.clone(), first.clone(), cx).detach();
                }
            }
            Err(message) => {
                output.update(cx, |log, cx| {
                    log.push(crate::output::Source::Editor, true, message.clone(), cx)
                });
                document.update(cx, |doc, cx| doc.report_error(message, cx));
            }
        });
    })
}

/// Starts a new, untitled file next to the files already open.
pub fn new_document(document: Entity<Document>, _: &mut Window, cx: &mut App) -> Task<()> {
    document.update(cx, |doc, cx| doc.open_scene(blank_scene(), None, cx));
    Task::ready(())
}

/// Packs the project of the open file, as saved, into one `.qmlbundle` file that the
/// Design Player runs on the desktop or in the browser (File > Export for Design
/// Player). Says in Output where it went. `Some(path)` writes there without asking.
pub fn export_bundle(
    document: Entity<Document>,
    output: Entity<crate::output::OutputLog>,
    to: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) -> Task<()> {
    window.spawn(cx, async move |cx| {
        if cfg!(target_family = "wasm") {
            report(
                &document,
                "Export for Design Player needs the desktop app: the browser keeps no project folder.".into(),
                cx,
            );
            return;
        }
        let Some(path) = document.read_with(cx, |doc, _| doc.path().map(Path::to_path_buf)) else {
            report(&document, "Save the file to export it.".into(), cx);
            return;
        };
        let main = crate::run::target(&path).file;
        let collected = cx
            .background_spawn({
                let main = main.clone();
                async move { player::bundle::collect(&main) }
            })
            .await;
        let (main_path, files) = match collected {
            Ok(found) => found,
            Err(err) => {
                report(&document, format!("Could not export: {err}"), cx);
                return;
            }
        };
        let target = match to {
            Some(target) => target,
            None => {
                let root = scene::components::project_root(main.parent().unwrap_or(Path::new(".")));
                let name = root
                    .file_name()
                    .map_or("design".to_string(), |n| n.to_string_lossy().to_string());
                let suggested = format!("{name}.{}", player::bundle::EXTENSION);
                let Ok(prompt) = cx.update(|_, cx| cx.prompt_for_new_path(&root, Some(&suggested)))
                else {
                    return;
                };
                match prompt.await {
                    Ok(Ok(Some(target))) => target,
                    Ok(Ok(None)) | Err(_) => return,
                    Ok(Err(err)) => {
                        report(&document, format!("Could not open the save dialog: {err}"), cx);
                        return;
                    }
                }
            }
        };
        let count = files.len();
        let bytes = player::bundle::write(&main_path, &files);
        let size = bytes.len();
        let written = cx
            .background_spawn({
                let target = target.clone();
                async move { std::fs::write(&target, bytes) }
            })
            .await;
        match written {
            Ok(()) => {
                let text = format!(
                    "Exported {count} files ({} KB) to {}. Run it with design-player, or put it beside the web player as design.qmlbundle.",
                    size.div_ceil(1024),
                    target.display()
                );
                output
                    .update(cx, |log, cx| {
                        log.push(crate::output::Source::Editor, false, text, cx)
                    });
            }
            Err(err) => report(
                &document,
                format!("Could not write {}: {err}", target.display()),
                cx,
            ),
        }
    })
}

fn report(document: &Entity<Document>, message: String, cx: &mut AsyncWindowContext) {
    document.update(cx, |doc, cx| doc.report_error(message, cx));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;
    use futures::FutureExt as _;
    use gpui::{TestAppContext, VisualTestContext};
    use scene::Op;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("studio-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<Document>, &mut VisualTestContext) {
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let document = workspace.read_with(cx, |workspace, _| workspace.document().clone());
        (document, cx)
    }

    fn rename_title(document: &Entity<Document>, name: &str, cx: &mut VisualTestContext) {
        document.update(cx, |doc, cx| {
            let id = doc.scene().find_by_name("title").map(|item| item.id);
            let id = id.unwrap_or_else(|| doc.scene().find_by_name("heading").unwrap().id);
            doc.transact("Rename", None, cx, |tx| {
                tx.apply(Op::RenameItem {
                    id,
                    name: name.into(),
                })
            })
            .unwrap();
        });
    }

    fn dirty(document: &Entity<Document>, cx: &mut VisualTestContext) -> bool {
        document.read_with(cx, |doc, _| doc.is_dirty())
    }

    #[gpui::test]
    fn save_as_then_save_tracks_dirty_state(cx: &mut TestAppContext) {
        let dir = TempDir::new("save");
        let (document, cx) = setup(cx);
        assert!(!dirty(&document, cx));

        rename_title(&document, "heading", cx);
        assert!(dirty(&document, cx));

        // The first save asks for a name and adds the extension.
        let saved = cx.update(|window, cx| save(document.clone(), false, window, cx));
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        let target = dir.0.join("login");
        cx.simulate_new_path_selection(|_| Some(target));
        cx.run_until_parked();
        assert!(saved.now_or_never().unwrap());

        let path = dir.0.join("login.qml");
        let on_disk = std::fs::read_to_string(&path).unwrap();
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.path(), Some(path.as_path()));
            assert_eq!(doc.display_name(), "login.qml");
            assert!(!doc.is_dirty());
            assert_eq!(on_disk, doc.scene().to_qml());
        });

        // Undo past the save point is dirty; redo back to it is clean.
        document.update(cx, |doc, cx| doc.undo(cx));
        assert!(dirty(&document, cx));
        document.update(cx, |doc, cx| doc.redo(cx));
        assert!(!dirty(&document, cx));

        // Selecting items never dirties the document.
        document.update(cx, |doc, cx| {
            let root = doc.scene().root();
            doc.selection().update(cx, |s, cx| s.select(root, cx));
        });
        assert!(!dirty(&document, cx));

        // A second save writes to the same file without asking.
        rename_title(&document, "headline", cx);
        let saved = cx.update(|window, cx| save(document.clone(), false, window, cx));
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
        assert!(saved.now_or_never().unwrap());
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("id: headline\n"));
        assert!(!dirty(&document, cx));
    }

    #[gpui::test]
    fn cancelling_the_save_dialog_saves_nothing(cx: &mut TestAppContext) {
        let (document, cx) = setup(cx);
        rename_title(&document, "heading", cx);
        let saved = cx.update(|window, cx| save(document.clone(), false, window, cx));
        cx.run_until_parked();
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert!(!saved.now_or_never().unwrap());
        assert!(dirty(&document, cx));
        assert!(document.read_with(cx, |doc, _| doc.path().is_none()));
    }

    fn write_other(dir: &TempDir) -> (PathBuf, SceneDocument) {
        let path = dir.0.join("other.qml");
        let mut other = scene::sample::screen01();
        let title = other.find_by_name("title").unwrap().id;
        other
            .apply(Op::RenameItem {
                id: title,
                name: "fromDisk".into(),
            })
            .unwrap();
        std::fs::write(&path, other.to_qml()).unwrap();
        (path, other)
    }

    #[gpui::test]
    fn open_adds_a_file_and_switching_keeps_each_as_it_was(cx: &mut TestAppContext) {
        let dir = TempDir::new("open");
        let (document, cx) = setup(cx);
        let (path, other) = write_other(&dir);

        rename_title(&document, "heading", cx);
        document.update(cx, |doc, cx| {
            let pressed = doc.scene().states()[0].id;
            doc.set_active_state(Some(pressed), cx);
        });

        let task = cx.update(|window, cx| open(document.clone(), window, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt(), "opening never asks to save");
        let chosen = path.clone();
        cx.simulate_path_prompt_response(|_| Some(vec![chosen]));
        cx.run_until_parked();
        task.now_or_never().unwrap();

        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene().to_qml(), other.to_qml());
            assert_eq!(doc.path(), Some(path.as_path()));
            assert!(!doc.is_dirty());
            assert_eq!(doc.undo_label(), None, "each file has its own history");
            assert_eq!(doc.active_state(), None);
            let files = doc.open_files();
            assert_eq!(files.len(), 2);
            assert!(files[0].dirty && !files[0].current);
            assert!(files[1].current && files[1].name == "other.qml");
        });

        // The first file comes back with its edit, undo history and state.
        document.update(cx, |doc, cx| doc.switch_to(0, cx));
        document.read_with(cx, |doc, _| {
            assert!(doc.scene().find_by_name("heading").is_some());
            assert_eq!(doc.undo_label(), Some("Rename"));
            assert!(doc.active_state().is_some());
        });

        // Opening a file that is already open edits it instead of loading it again.
        cx.update(|_, cx| open_path(document.clone(), path.clone(), cx))
            .detach();
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.open_files().len(), 2);
            assert_eq!(doc.current_index(), 1);
        });
    }

    #[gpui::test]
    fn closing_asks_about_unsaved_changes(cx: &mut TestAppContext) {
        let dir = TempDir::new("close");
        let (document, cx) = setup(cx);
        let (path, _) = write_other(&dir);
        rename_title(&document, "heading", cx);
        cx.update(|_, cx| open_path(document.clone(), path, cx))
            .detach();
        cx.run_until_parked();

        // Closing the dirty first file: Cancel keeps it, Don't Save drops it.
        let task = cx.update(|window, cx| close(document.clone(), Some(0), window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        task.now_or_never().unwrap();
        assert_eq!(document.read_with(cx, |doc, _| doc.open_files().len()), 2);

        let task = cx.update(|window, cx| close(document.clone(), Some(0), window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        task.now_or_never().unwrap();
        document.read_with(cx, |doc, _| {
            let files = doc.open_files();
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "other.qml");
            assert!(doc.scene().find_by_name("fromDisk").is_some());
        });

        // Closing the last clean file leaves an untitled one, without asking.
        let task = cx.update(|window, cx| close(document.clone(), None, window, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        task.now_or_never().unwrap();
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.open_files().len(), 1);
            assert!(doc.path().is_none());
        });
    }

    #[gpui::test]
    fn quitting_asks_about_each_unsaved_file(cx: &mut TestAppContext) {
        let dir = TempDir::new("quit");
        let (document, cx) = setup(cx);
        let (path, _) = write_other(&dir);
        rename_title(&document, "heading", cx);
        cx.update(|_, cx| open_path(document.clone(), path, cx))
            .detach();
        cx.run_until_parked();
        document.update(cx, |doc, cx| {
            let id = doc.scene().find_by_name("fromDisk").unwrap().id;
            doc.transact("Rename", None, cx, |tx| {
                tx.apply(Op::RenameItem {
                    id,
                    name: "changed".into(),
                })
            })
            .unwrap();
        });

        let task = cx.update(|window, cx| confirm_discard_all(document.clone(), window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        assert!(
            cx.has_pending_prompt(),
            "the second file is asked about too"
        );
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        assert!(task.now_or_never().unwrap());

        let task = cx.update(|window, cx| confirm_discard_all(document.clone(), window, cx));
        cx.run_until_parked();
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!task.now_or_never().unwrap());
    }

    #[gpui::test]
    fn a_bad_file_leaves_the_document_alone(cx: &mut TestAppContext) {
        let dir = TempDir::new("bad");
        let (document, cx) = setup(cx);
        let before = document.read_with(cx, |doc, _| doc.scene().clone());

        let path = dir.0.join("bad.qml");
        std::fs::write(&path, "import QtQuick\nRectangle {\n    width: (1\n}\n").unwrap();
        cx.update(|_, cx| open_path(document.clone(), path, cx))
            .detach();
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            assert_eq!(*doc.scene(), before);
            let error = doc.last_error().unwrap();
            assert!(error.contains("bad.qml"), "{error}");
            assert!(error.contains("line 4, column 1"), "{error}");
        });

        let missing = dir.0.join("missing.qml");
        cx.update(|_, cx| open_path(document.clone(), missing, cx))
            .detach();
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            assert_eq!(*doc.scene(), before);
            assert!(doc.path().is_none());
        });
    }

    #[gpui::test]
    fn new_adds_an_untitled_file(cx: &mut TestAppContext) {
        let (document, cx) = setup(cx);
        rename_title(&document, "heading", cx);
        let task = cx.update(|window, cx| new_document(document.clone(), window, cx));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        task.now_or_never().unwrap();
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene().item_count(), 1);
            assert!(doc.path().is_none());
            assert!(!doc.is_dirty());
            assert_eq!(doc.open_files().len(), 2);
            assert!(doc.open_files()[0].dirty);
        });
    }

    #[test]
    fn adds_the_extension_only_when_missing() {
        assert_eq!(
            with_extension("/tmp/login".into()),
            PathBuf::from("/tmp/login.qml")
        );
        assert_eq!(
            with_extension("/tmp/login.ui.qml".into()),
            PathBuf::from("/tmp/login.ui.qml")
        );
        assert_eq!(
            with_extension("/tmp/login.txt".into()),
            PathBuf::from("/tmp/login.txt")
        );
    }

    #[test]
    fn atomic_write_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("studio-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.qml");
        write_atomically(&path, "one").unwrap();
        write_atomically(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(leftovers, 1, "no temporary files are left behind");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[gpui::test]
    fn import_design_writes_and_opens_the_screen(cx: &mut TestAppContext) {
        let dir = TempDir::new("import-design");
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let output = workspace.read_with(cx, |w, _| w.output().clone());

        // Without a saved file there is no folder to import into.
        cx.update(|window, cx| import_design(document.clone(), output.clone(), window, cx))
            .detach();
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
        document.read_with(cx, |doc, _| {
            assert!(doc.last_error().unwrap().contains("Save the file first"))
        });

        let main = dir.0.join("main.qml");
        std::fs::write(&main, scene::sample::screen01().to_qml()).unwrap();
        cx.update(|_, cx| open_path(document.clone(), main.clone(), cx))
            .detach();
        cx.run_until_parked();
        let metadata = dir.0.join("design.metadata");
        std::fs::write(
            &metadata,
            r#"{"documentInfo":{"name":"Home"},"artboards":[{"name":"Home","x":0,"y":0,
            "width":320,"height":480,"layerIndex":0,
            "metadata":{"qmlId":"home","uuid":"u1","exportType":"component"},
            "children":[{"name":"Hello","x":10,"y":20,"width":100,"height":30,"layerIndex":0,
            "metadata":{"qmlId":"hello","uuid":"u2","exportType":"child",
            "textDetails":{"fontSize":20,"contents":"Hello"}}}]}]}"#,
        )
        .unwrap();
        cx.update(|window, cx| import_design(document.clone(), output.clone(), window, cx))
            .detach();
        cx.run_until_parked();
        cx.simulate_path_prompt_response(|_| Some(vec![metadata]));
        cx.run_until_parked();

        let home = dir.0.join("Home.qml");
        assert!(home.exists());
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.path(), Some(home.as_path()));
            assert!(doc.scene().find_by_name("hello").is_some());
        });
        output.read_with(cx, |log, _| {
            let last = log.lines().back().unwrap();
            assert!(
                last.text.starts_with("Imported Home as 1 file"),
                "{}",
                last.text
            );
            assert!(!last.error);
        });
    }
}
