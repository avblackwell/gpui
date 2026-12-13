//! 2D effects: adding one puts a MultiEffect next to its source, filling it, hides the
//! source and imports QtQuick.Effects, all in one undo step; removing it shows the source
//! again. Items placed by a layout are refused.

use scene::multi_effect::{add_ops, presets, remove_ops, MULTI_EFFECT};
use scene::{PropValue, SceneDocument};

const FILE: &str = r##"import QtQuick
import QtQuick.Layouts

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: card
        x: 20
        y: 20
        width: 100
        height: 60
        color: "#2d9cdb"
    }

    RowLayout {
        id: row

        Rectangle {
            id: cell
        }
    }
}
"##;

#[test]
fn effects_are_added_and_removed() {
    let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
    let original = doc.to_qml();
    let card = doc.find_by_name("card").unwrap().id;
    let (effect, ops) = add_ops(&doc, card, "Drop Shadow").unwrap();
    doc.apply_all(ops).unwrap();
    let text = doc.to_qml();
    assert!(text.contains("import QtQuick.Effects\n"), "{text}");
    assert!(
        text.contains("    MultiEffect {\n        id: cardEffect1\n        source: card\n"),
        "{text}"
    );
    assert!(text.contains("        anchors.fill: card\n"), "{text}");
    assert!(text.contains("        shadowEnabled: true\n"), "{text}");
    assert_eq!(
        doc.item(card).unwrap().props.get("visible"),
        Some(&PropValue::Bool(false))
    );
    assert_eq!(doc.index_in_parent(effect), Some(1));
    // It reads back as the same effect.
    let reread = SceneDocument::from_qml(&text).unwrap();
    assert!(reread.warnings.is_empty(), "{:?}", reread.warnings);
    assert_eq!(reread.document.to_qml(), text);
    assert_eq!(scene::diagnostics::check(&reread.document), vec![]);

    doc.apply_all(remove_ops(&doc, effect)).unwrap();
    assert!(doc.item(effect).is_none());
    assert_eq!(doc.item(card).unwrap().props.get("visible"), None);
    // Applying the inverses, as undo does, gives the file back.
    let mut fresh = SceneDocument::from_qml(FILE).unwrap().document;
    let (_, ops) = add_ops(&fresh, card, "Glow").unwrap();
    let applied = fresh.apply_all(ops).unwrap();
    fresh.apply_all(applied.inverses.into_iter().rev()).unwrap();
    assert_eq!(fresh.to_qml(), original);
}

#[test]
fn every_preset_applies_and_layouts_are_refused() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let card = doc.find_by_name("card").unwrap().id;
    for (name, _) in presets() {
        let (_, ops) = add_ops(&doc, card, name).unwrap();
        let mut copy = doc.clone();
        copy.apply_all(ops).unwrap();
        assert!(copy.items().any(|i| i.type_name == MULTI_EFFECT), "{name}");
    }
    let cell = doc.find_by_name("cell").unwrap().id;
    assert!(add_ops(&doc, cell, "Blur").unwrap_err().contains("layout"));
    assert!(add_ops(&doc, doc.root(), "Blur").is_err());
}
