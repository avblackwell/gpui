//! Replacing the whole document from code, as the Code view does.

use scene::{Op, PropValue, SceneDocument};

const QML: &str = "import QtQuick\n\nRectangle {\n    id: root\n    width: 200 // wide\n\n    Text {\n        text: \"Hi\"\n    }\n}\n";

#[test]
fn replace_document_round_trips_and_undoes() {
    let mut doc = SceneDocument::from_qml(QML).unwrap().document;
    let edited = QML.replace("200", "320");
    let loaded = SceneDocument::from_qml(&edited).unwrap();
    // Offsets point at each item's type name; the unnamed Text gets a generated name.
    let text_item = loaded.document.find_by_name("text1").unwrap().id;
    let at = loaded.offsets[&text_item];
    assert!(edited[at..].starts_with("Text {"));
    assert!(edited[loaded.offsets[&loaded.document.root()]..].starts_with("Rectangle {"));

    let revision = doc.revision();
    let inverse = doc
        .apply(Op::ReplaceDocument {
            document: Box::new(loaded.document),
        })
        .unwrap();
    assert_eq!(
        doc.resolve(doc.root(), "width", None),
        Some(PropValue::Number(320.))
    );
    // The new text is written back exactly, comments and all.
    assert_eq!(doc.to_qml(), edited);
    assert!(doc.revision() >= revision);
    doc.apply(inverse).unwrap();
    assert_eq!(doc.to_qml(), QML);
}
