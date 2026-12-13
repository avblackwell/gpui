//! Bindings the model keeps as text, such as anchors: editing them with
//! `Op::SetFileBinding`, writing them back and undoing.

use scene::{Evaluator, Op, OpError, SceneDocument};

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

const FILE: &str = "import QtQuick

Rectangle {
    id: root
    width: 200
    height: 100

    Rectangle {
        id: box
        width: 20
        height: 20
        anchors.left: parent.left // keep me
        anchors.leftMargin: 4
    }
}
";

#[test]
fn unchanged_bindings_keep_their_text() {
    assert_eq!(load(FILE).to_qml(), FILE);
}

#[test]
fn edits_add_change_and_remove_bindings() {
    let mut doc = load(FILE);
    let id = doc.find_by_name("box").unwrap().id;
    doc.apply(Op::SetFileBinding {
        id,
        name: "anchors.leftMargin".into(),
        value: Some("10".into()),
    })
    .unwrap();
    doc.apply(Op::SetFileBinding {
        id,
        name: "anchors.bottom".into(),
        value: Some("parent.bottom".into()),
    })
    .unwrap();
    let inverse = doc
        .apply(Op::SetFileBinding {
            id,
            name: "anchors.left".into(),
            value: None,
        })
        .unwrap();
    let text = doc.to_qml();
    assert!(text.contains("anchors.leftMargin: 10\n"), "{text}");
    assert!(text.contains("anchors.bottom: parent.bottom\n"), "{text}");
    assert!(!text.contains("anchors.left:"), "{text}");

    // The canvas sees the new anchors.
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.geometry(id).origin.y, 80.);

    // Undo puts the original text back, comment included.
    doc.apply(inverse).unwrap();
    assert!(doc
        .to_qml()
        .contains("anchors.left: parent.left // keep me\n"));
    let reread = load(&doc.to_qml());
    let id = reread.find_by_name("box").unwrap().id;
    assert_eq!(
        reread.file_binding(id, "anchors.bottom").unwrap().source,
        "parent.bottom"
    );
}

#[test]
fn bindings_on_new_items_are_written() {
    let mut doc = load("import QtQuick\nItem {\n    Item {\n        id: a\n    }\n}\n");
    let id = doc.find_by_name("a").unwrap().id;
    doc.apply(Op::SetFileBinding {
        id,
        name: "anchors.fill".into(),
        value: Some("parent".into()),
    })
    .unwrap();
    assert_eq!(
        doc.to_qml(),
        "import QtQuick\nItem {\n    Item {\n        id: a\n        anchors.fill: parent\n    }\n}\n"
    );
}

#[test]
fn known_properties_and_bad_names_are_refused() {
    let mut doc = load(FILE);
    let id = doc.find_by_name("box").unwrap().id;
    let set = |name: &str, value: &str| Op::SetFileBinding {
        id,
        name: name.into(),
        value: Some(value.into()),
    };
    assert!(matches!(
        doc.apply(set("width", "3")),
        Err(OpError::DuplicateName(_))
    ));
    assert!(matches!(
        doc.apply(set("anchors..left", "x")),
        Err(OpError::InvalidName(_))
    ));
    assert!(doc.apply(set("anchors.top", "  ")).is_err());
}

#[test]
fn bindings_read_globals_by_dotted_name() {
    use std::collections::HashMap;
    use std::sync::Arc;
    let mut doc = scene::SceneDocument::from_qml(
        "import QtQuick\nimport Generated.DesignSystem\nRectangle {\n    id: root\n    width: Brand.numbers.size * 2\n    color: Brand.colors.primary\n}\n",
    )
    .unwrap()
    .document;
    let root = doc.root();
    assert_ne!(
        scene::Evaluator::new(&doc, None).number(root, "width"),
        Some(42.),
        "unknown until set"
    );
    doc.set_globals(Arc::new(HashMap::from([
        (
            "Brand.numbers.size".to_string(),
            scene::PropValue::Number(21.),
        ),
        (
            "Brand.colors.primary".to_string(),
            scene::PropValue::Color(scene::Rgba::rgb(0xff0000)),
        ),
    ])));
    let eval = scene::Evaluator::new(&doc, None);
    assert_eq!(eval.number(root, "width"), Some(42.));
    assert_eq!(eval.color(root, "color"), Some(scene::Rgba::rgb(0xff0000)));
}
