//! Adding and removing module imports.

use scene::{Op, RemoveModuleError, SceneDocument};

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

#[test]
fn imported_modules_list_the_header_then_added_ones() {
    let mut doc =
        load("import QtQuick\nimport QtQuick.Controls 2.15\nimport \"ui\"\n\nItem {\n}\n");
    assert_eq!(doc.imported_modules(), ["QtQuick", "QtQuick.Controls"]);
    assert!(!doc.importable_modules().contains(&"QtQuick".to_string()));
    assert!(doc
        .importable_modules()
        .contains(&"QtQuick.Layouts".to_string()));
    doc.apply(Op::AddImport {
        module: "QtQuick.Layouts".into(),
    })
    .unwrap();
    assert_eq!(
        doc.imported_modules(),
        ["QtQuick", "QtQuick.Controls", "QtQuick.Layouts"]
    );
}

#[test]
fn removing_a_module_drops_its_line_and_undoes() {
    let text = "// Header comment\nimport QtQuick\nimport QtQuick.Controls 2.15\nimport QtQuick.Shapes\n\nItem {}\n";
    let mut doc = load(text);
    let ops = doc.remove_module_ops("QtQuick.Controls").unwrap();
    let mut undo = Vec::new();
    for op in ops {
        undo.push(doc.apply(op).unwrap());
    }
    assert_eq!(
        doc.to_qml(),
        "// Header comment\nimport QtQuick\nimport QtQuick.Shapes\n\nItem {}\n"
    );
    assert!(!doc.has_import("QtQuick.Controls"));
    for op in undo.into_iter().rev() {
        doc.apply(op).unwrap();
    }
    assert_eq!(doc.to_qml(), text);
}

#[test]
fn a_module_in_use_cannot_be_removed() {
    let mut doc = load("import QtQuick\nimport QtQuick.Controls\n\nItem {\n    Button {}\n}\n");
    assert_eq!(
        doc.remove_module_ops("QtQuick.Controls"),
        Err(RemoveModuleError::InUse(vec!["Button".into()]))
    );
    assert_eq!(
        doc.remove_module_ops("QtQuick.Layouts"),
        Err(RemoveModuleError::NotImported)
    );
    // An import added by an edit goes the same way.
    doc.apply(Op::AddImport {
        module: "QtQuick.Layouts".into(),
    })
    .unwrap();
    for op in doc.remove_module_ops("QtQuick.Layouts").unwrap() {
        doc.apply(op).unwrap();
    }
    assert!(!doc.has_import("QtQuick.Layouts"));
}
