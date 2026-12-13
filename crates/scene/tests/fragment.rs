//! Copying items as QML text and pasting them back.

use scene::{Op, PropValue, SceneDocument};

const FILE: &str = r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: card
        x: 10
        width: card.height * 2
        height: 40

        Text {
            text: "card"
        }
    }

    Rectangle {
        id: other
        x: 100
        width: 20
        height: 20
    }
}
"#;

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

#[test]
fn pasting_a_copy_renames_its_ids_and_references() {
    let mut doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    let text = doc.items_qml(&[card]);
    let fragment = doc.read_fragment(&text).unwrap();
    assert!(fragment.imports.is_empty());
    assert_eq!(fragment.subtrees.len(), 1);
    let subtree = &fragment.subtrees[0];
    assert_eq!(subtree.items.len(), 2);
    let copy = &subtree.items[0];
    assert_eq!(copy.name, "card1");
    match copy.props.get("width") {
        Some(PropValue::Binding(expr)) => assert_eq!(expr.source, "card1.height * 2"),
        other => panic!("{other:?}"),
    }
    let root = doc.root();
    doc.apply(Op::InsertItem {
        subtree: subtree.clone(),
        parent: root,
        index: 2,
    })
    .unwrap();
    let qml = doc.to_qml();
    assert!(qml.contains("id: card1"), "{qml}");
    // Paste again: the new copy avoids both names.
    let again = doc.read_fragment(&text).unwrap();
    assert_eq!(again.subtrees[0].items[0].name, "card2");
}

#[test]
fn several_items_copy_inside_a_wrapper_and_paste_as_siblings() {
    let doc = load(FILE);
    let ids = [
        doc.find_by_name("card").unwrap().id,
        doc.find_by_name("other").unwrap().id,
    ];
    let text = doc.items_qml(&ids);
    assert!(text.contains(scene::SEVERAL_ITEMS), "{text}");
    let mut target = load("import QtQuick\n\nItem {\n    id: page\n}\n");
    let fragment = target.read_fragment(&text).unwrap();
    assert_eq!(fragment.imports, vec!["QtQuick.Controls".to_string()]);
    let names: Vec<_> = fragment
        .subtrees
        .iter()
        .map(|s| s.items[0].name.clone())
        .collect();
    assert_eq!(names, ["card", "other"]);
    let root = target.root();
    for (index, subtree) in fragment.subtrees.into_iter().enumerate() {
        target
            .apply(Op::InsertItem {
                subtree,
                parent: root,
                index,
            })
            .unwrap();
    }
    assert_eq!(target.item(root).unwrap().children.len(), 2);
}

#[test]
fn generated_names_avoid_the_document() {
    let doc = load(FILE);
    // The Text inside card is called text1 in both files: the paste must not reuse it.
    let text = "import QtQuick\n\nText {\n    text: \"hi\"\n}\n";
    let mut doc2 = load("import QtQuick\n\nItem {\n    Text { id: text1 }\n}\n");
    let fragment = doc2.read_fragment(text).unwrap();
    assert_eq!(fragment.subtrees[0].items[0].name, "text2");
    let root = doc2.root();
    doc2.apply(Op::InsertItem {
        subtree: fragment.subtrees.into_iter().next().unwrap(),
        parent: root,
        index: 1,
    })
    .unwrap();
    drop(doc);
}
