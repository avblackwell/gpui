//! Project components: Create Component moves the selected item into a file of its own and
//! puts an instance in its place; Go into Component opens an instance's file, with a way
//! back.

use std::path::{Path, PathBuf};

use gpui::{App, Entity, Task};
use scene::components;

use crate::document::Document;

/// Moves the primary selection into a new component file next to the open file, named
/// after the item's id, and replaces it with an instance. One undo step; undo leaves the
/// file on disk, as Qt Design Studio does. Returns the component's file.
pub fn create_component(document: &Entity<Document>, cx: &mut App) -> Option<PathBuf> {
    let (id, dir) = {
        let doc = document.read(cx);
        let id = doc.selection().read(cx).primary()?;
        let Some(dir) = doc.path().and_then(Path::parent).map(Path::to_path_buf) else {
            document.update(cx, |doc, cx| {
                doc.report_error(
                    "Save the file first: a component is written next to it.",
                    cx,
                )
            });
            return None;
        };
        (id, dir)
    };
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let item = scene.item(id)?;
        let name = components::suggest_name(item, scene.types(), Some(&dir));
        let extraction = match components::extract(scene, id, &name) {
            Ok(extraction) => extraction,
            Err(message) => {
                doc.report_error(message, cx);
                return None;
            }
        };
        let path = components::file_of(&dir, &name);
        if let Err(err) = std::fs::write(&path, &extraction.text) {
            doc.report_error(format!("Could not write {}: {err}", path.display()), cx);
            return None;
        }
        doc.register_component(extraction.info, &dir, cx);
        let done = doc.transact(
            format!("Create Component {name}"),
            Some(vec![extraction.instance]),
            cx,
            |tx| extraction.ops.into_iter().try_for_each(|op| tx.apply(op)),
        );
        if done.is_err() {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        Some(path)
    })
}

/// The file of the selected instance's component, if it is a project component whose file
/// exists.
pub fn component_file(document: &Entity<Document>, cx: &App) -> Option<PathBuf> {
    let doc = document.read(cx);
    let id = doc.selection().read(cx).primary()?;
    let item = doc.scene().item(id)?;
    let info = doc.scene().types().get(&item.type_name)?;
    if !components::is_component(info) {
        return None;
    }
    let path = components::file_of(doc.path()?.parent()?, info.name);
    path.exists().then_some(path)
}

/// Opens the selected instance's component file (F2), remembering the way back.
pub fn go_into_component(document: &Entity<Document>, cx: &mut App) -> Task<()> {
    let Some(target) = component_file(document, cx) else {
        document.update(cx, |doc, cx| {
            doc.report_error("Select an instance of a component from this project.", cx)
        });
        return Task::ready(());
    };
    let from = document.read(cx).path().map(Path::to_path_buf);
    if let Some(from) = from {
        document.update(cx, |doc, _| doc.push_trail(from, target.clone()));
    }
    crate::files::open_path(document.clone(), target, cx)
}

/// Returns from a component to the file it was entered from.
pub fn go_back(document: &Entity<Document>, cx: &mut App) -> Task<()> {
    let Some(back) = document.read(cx).back_target().map(Path::to_path_buf) else {
        return Task::ready(());
    };
    document.update(cx, |doc, _| doc.pop_trail());
    crate::files::open_path(document.clone(), back, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;
    use gpui::{TestAppContext, VisualTestContext};

    const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: header
        x: 20
        y: 30
        width: 200
        height: 40
        color: "#2d9cdb"

        Text {
            id: title
            text: "Hello"
        }
    }
}
"##;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("studio-components-{name}-{}", std::process::id()));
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

    fn setup(
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, Entity<Document>, &mut VisualTestContext) {
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        cx.run_until_parked();
        (workspace, document, cx)
    }

    fn path(document: &Entity<Document>, cx: &mut VisualTestContext) -> Option<PathBuf> {
        document.read_with(cx, |doc, _| doc.path().map(Path::to_path_buf))
    }

    #[gpui::test]
    fn create_go_into_and_come_back(cx: &mut TestAppContext) {
        let dir = TempDir::new("create");
        let (workspace, document, cx) = setup(cx);
        let screen = dir.0.join("Screen01.qml");
        std::fs::write(&screen, FILE).unwrap();
        cx.update(|_, cx| crate::files::open_path(document.clone(), screen.clone(), cx))
            .detach();
        cx.run_until_parked();
        assert_eq!(path(&document, cx), Some(screen.clone()));

        document.update(cx, |doc, cx| {
            let header = doc.scene().find_by_name("header").unwrap().id;
            doc.selection().update(cx, |s, cx| s.select(header, cx));
        });
        let made = cx.update(|_, cx| create_component(&document, cx));
        let component = dir.0.join("Header.qml");
        assert_eq!(made.as_deref(), Some(component.as_path()));
        let text = std::fs::read_to_string(&component).unwrap();
        assert!(text.contains("text: \"Hello\""), "{text}");
        document.read_with(cx, |doc, cx| {
            let instance = doc.scene().find_by_name("header").unwrap();
            assert_eq!(&*instance.type_name, "Header");
            assert!(doc.scene().find_by_name("title").is_none());
            assert_eq!(doc.selection().read(cx).items(), [instance.id]);
            assert_eq!(doc.undo_label(), Some("Create Component Header"));
        });
        // It is in the library, under My Components.
        let components = workspace.read_with(cx, |w, _| w.components().clone());
        let mine = components.read_with(cx, |c, cx| {
            c.visible(cx)
                .into_iter()
                .find(|(group, _)| *group == scene::components::GROUP)
                .map(|(_, items)| items.iter().map(|c| c.type_name).collect::<Vec<_>>())
        });
        assert_eq!(mine, Some(vec!["Header"]));
        // And a second instance can be added from it.
        let root = document.read_with(cx, |doc, _| doc.scene().root());
        let added = cx.update(|_, cx| {
            crate::commands::insert_component(
                &document,
                "Header",
                root,
                1,
                gpui::Point::new(10., 200.),
                cx,
            )
        });
        let added = added.expect("added an instance");
        document.read_with(cx, |doc, _| {
            let item = doc.scene().item(added).unwrap();
            assert_eq!(&*item.type_name, "Header");
            assert_eq!(item.name, "header1");
            assert!(!doc.scene().to_qml().contains("import \"\""));
        });
        document.update(cx, |doc, cx| doc.undo(cx));

        // F2 goes into it, and the canvas offers the way back.
        document.update(cx, |doc, cx| {
            let header = doc.scene().find_by_name("header").unwrap().id;
            doc.selection().update(cx, |s, cx| s.select(header, cx));
        });
        cx.update(|_, cx| go_into_component(&document, cx)).detach();
        cx.run_until_parked();
        assert_eq!(path(&document, cx), Some(component.clone()));
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.back_target(), Some(screen.as_path()));
            assert!(doc.scene().find_by_name("title").is_some());
        });
        assert!(cx.debug_bounds("canvas-component-back").is_some());
        cx.update(|_, cx| go_back(&document, cx)).detach();
        cx.run_until_parked();
        assert_eq!(path(&document, cx), Some(screen.clone()));
        document.read_with(cx, |doc, _| assert_eq!(doc.back_target(), None));
        assert!(cx.debug_bounds("canvas-component-back").is_none());

        // Undo puts the item back; the file stays.
        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            assert_eq!(doc.scene().to_qml(), FILE);
        });
        assert!(component.exists());
    }

    #[gpui::test]
    fn an_untitled_file_or_plain_item_is_refused(cx: &mut TestAppContext) {
        let (_, document, cx) = setup(cx);
        document.update(cx, |doc, cx| {
            let header = doc.scene().find_by_name("header").unwrap().id;
            doc.selection().update(cx, |s, cx| s.select(header, cx));
        });
        assert!(cx.update(|_, cx| create_component(&document, cx)).is_none());
        document.read_with(cx, |doc, _| {
            assert!(doc.last_error().unwrap().contains("Save the file first"));
        });
        // Header is a Rectangle here, not a component.
        assert!(cx.update(|_, cx| component_file(&document, cx)).is_none());
        cx.update(|_, cx| go_into_component(&document, cx)).detach();
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            assert!(doc.last_error().unwrap().contains("Select an instance"));
            assert_eq!(doc.path(), None);
        });
    }
}
