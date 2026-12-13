//! List models and views: ListModel elements, inline models and delegates load, evaluate
//! into rows, edit through ops with undo, and save in place.

use scene::catalog;
use scene::list_model::{roles, value_source, value_text, ListElement};
use scene::{Evaluator, Op, PropValue, SceneDocument};

const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 300
    height: 400

    ListModel {
        id: fruitModel
        ListElement {
            name: "Apple"
            cost: 2.45
        }
        ListElement {
            name: "Orange"
            cost: 3.25
        }
    }

    ListView {
        id: list
        width: 280
        height: 300
        model: fruitModel
        delegate: Rectangle {
            width: 280
            height: 40
            color: "#ddeeff"
            Text {
                text: name + " $" + cost
            }
        }
    }

    GridView {
        id: grid
        model: ListModel {
            ListElement { name: "A" }
        }
        delegate: Text { text: name + index }
    }

    Repeater {
        id: repeater
        model: 3
    }
}
"##;

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

fn element(pairs: &[(&str, &str)]) -> ListElement {
    pairs
        .iter()
        .map(|(r, v)| (r.to_string(), v.to_string()))
        .collect()
}

#[test]
fn models_read_and_round_trip() {
    let doc = load(FILE);
    assert_eq!(doc.to_qml(), FILE);
    let id = |name| doc.find_by_name(name).unwrap().id;
    let elements = doc.list_elements(id("fruitModel")).unwrap();
    assert_eq!(elements.len(), 2);
    assert_eq!(roles(elements), ["name", "cost"]);
    assert_eq!(doc.list_elements(id("grid")).unwrap().len(), 1);
    assert!(doc.list_elements(id("list")).is_none());
    assert!(doc
        .delegate(id("list"))
        .unwrap()
        .starts_with("Rectangle {\n    width: 280"));
    assert!(doc.delegate(id("list")).unwrap().ends_with("\n}"));
}

#[test]
fn views_give_rows_and_delegates_see_roles() {
    let doc = load(FILE);
    let id = |name| doc.find_by_name(name).unwrap().id;
    let eval = Evaluator::new(&doc, None);
    let rows = eval.model_rows(id("list"));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["name"], PropValue::String("Orange".into()));
    assert_eq!(rows[1]["cost"], PropValue::Number(3.25));
    assert_eq!(rows[1]["index"], PropValue::Number(1.));
    assert_eq!(eval.model_rows(id("grid")).len(), 1);
    assert_eq!(eval.model_rows(id("repeater")).len(), 3);

    let mut delegate = doc.delegate_document(id("list")).unwrap();
    let mut globals = (**delegate.globals()).clone();
    globals.extend(rows[1].clone());
    delegate.set_globals(std::sync::Arc::new(globals));
    let text = delegate.items().find(|i| i.type_name == "Text").unwrap().id;
    let eval = Evaluator::new(&delegate, None);
    assert_eq!(eval.text(text, "text").as_deref(), Some("Orange $3.25"));
}

#[test]
fn elements_and_delegates_edit_with_undo() {
    let mut doc = load(FILE);
    let model = doc.find_by_name("fruitModel").unwrap().id;
    let list = doc.find_by_name("list").unwrap().id;
    let mut elements = doc.list_elements(model).unwrap().to_vec();
    elements.push(element(&[("name", "\"Pear\""), ("cost", "1.5")]));
    elements[0][1].1 = "2.5".into();
    let undo = doc
        .apply(Op::SetListElements {
            id: model,
            elements: Some(elements),
        })
        .unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains("        ListElement {\n            name: \"Apple\"\n            cost: 2.5\n        }\n        ListElement {\n            name: \"Orange\""),
        "{text}"
    );
    assert!(text.contains("            name: \"Pear\"\n            cost: 1.5\n        }\n    }\n"));
    doc.apply(undo).unwrap();
    assert_eq!(doc.to_qml(), FILE);

    let undo = doc
        .apply(Op::SetDelegate {
            id: list,
            source: Some("Text {\n    text: name\n}".into()),
        })
        .unwrap();
    assert!(doc
        .to_qml()
        .contains("        model: fruitModel\n        delegate: Text {\n            text: name\n        }\n    }"));
    doc.apply(undo).unwrap();
    assert_eq!(doc.to_qml(), FILE);

    // Bad input is refused.
    assert!(doc
        .apply(Op::SetListElements {
            id: model,
            elements: Some(vec![element(&[("Name", "1")])]),
        })
        .is_err());
    assert!(doc
        .apply(Op::SetDelegate {
            id: list,
            source: Some("Text {".into()),
        })
        .is_err());
    // A view with a `model` property cannot also get an inline model.
    assert!(doc
        .apply(Op::SetListElements {
            id: list,
            elements: Some(vec![]),
        })
        .is_err());
}

#[test]
fn new_views_start_with_a_model_and_delegate() {
    let mut doc = load("import QtQuick\n\nItem {\n    id: root\n}\n");
    for type_name in ["ListView", "GridView", "PathView", "ListModel"] {
        let (id, ops) =
            catalog::component(type_name)
                .unwrap()
                .insert_ops(&doc, doc.root(), 0, 0., 0.);
        doc.apply_all(ops).unwrap();
        assert_eq!(doc.list_elements(id).unwrap().len(), 4, "{type_name}");
        let eval = Evaluator::new(&doc, None);
        if type_name != "ListModel" {
            assert_eq!(eval.model_rows(id).len(), 4);
            assert!(doc.delegate_document(id).is_some());
        }
    }
    let text = doc.to_qml();
    let reloaded = load(&text);
    assert_eq!(reloaded.to_qml(), text);
    assert!(text.contains("        model: ListModel {\n            ListElement {\n                name: \"Grey\"\n                colorCode: \"grey\"\n            }\n"), "{text}");
    assert!(
        text.contains("        path: Path {\n            startX: 120"),
        "{text}"
    );
}

#[test]
fn editor_values_quote_text() {
    assert_eq!(value_source("Apple"), "\"Apple\"");
    assert_eq!(value_source("2.5"), "2.5");
    assert_eq!(value_source("true"), "true");
    assert_eq!(value_source("say \"hi\""), "\"say \\\"hi\\\"\"");
    assert_eq!(value_text("\"say \\\"hi\\\"\""), "say \"hi\"");
    assert_eq!(value_text("3"), "3");
}

#[test]
fn placeholder_models_and_context_fill_in_what_the_file_lacks() {
    let doc_text = "import QtQuick\n\nRectangle {\n    id: root\n    width: parent.width\n    height: parent.height / 2\n\n    ListView {\n        id: list\n        model: dataModel\n        delegate: Text { text: name }\n    }\n}\n";
    let mut doc = load(doc_text);
    let root = doc.root();
    let list = doc.find_by_name("list").unwrap().id;
    assert_eq!(Evaluator::new(&doc, None).model_rows(list).len(), 0);
    assert_eq!(Evaluator::new(&doc, None).number(root, "width"), Some(0.));
    doc.set_globals(std::sync::Arc::new(
        [
            ("parent.width".to_string(), PropValue::Number(640.)),
            ("parent.height".to_string(), PropValue::Number(300.)),
        ]
        .into(),
    ));
    doc.set_models(std::sync::Arc::new(
        [(
            "dataModel".to_string(),
            vec![element(&[("name", "\"Ariane\"")])],
        )]
        .into(),
    ));
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.number(root, "width"), Some(640.));
    assert_eq!(eval.number(root, "height"), Some(150.));
    let rows = eval.model_rows(list);
    assert_eq!(rows[0]["name"], PropValue::String("Ariane".into()));
    assert_eq!(doc.to_qml(), doc_text);
}

/// Delegates as hand-written QML has them: the Repeater's delegate as its default
/// property, and `required property` for the model's roles.
#[test]
fn repeater_default_delegates_and_required_roles() {
    let text = r##"import QtQuick

Column {
    id: column
    Repeater {
        model: ListModel {
            ListElement { name: "Alpha" }
            ListElement { name: "Beta" }
        }
        Text {
            required property string name
            text: name
            font.pixelSize: 40
        }
    }
}
"##;
    let doc = load(text);
    let repeater = doc.item(doc.root()).unwrap().children[0];
    assert!(doc.item(repeater).unwrap().children.is_empty());
    assert!(doc.delegate(repeater).unwrap().starts_with("Text {"));
    assert_eq!(doc.to_qml(), text);

    let delegate = doc.delegate_document(repeater).unwrap();
    let rows = scene::Evaluator::new(&doc, None).model_rows(repeater);
    assert_eq!(rows.len(), 2);
    let mut with_row = delegate.clone();
    let mut globals = (**with_row.globals()).clone();
    globals.extend(rows[1].clone());
    with_row.set_globals(std::sync::Arc::new(globals));
    let eval = scene::Evaluator::new(&with_row, None);
    assert_eq!(eval.text(with_row.root(), "text").as_deref(), Some("Beta"));
    let cells = scene::Evaluator::new(&doc, None).repeater_cells(repeater);
    assert_eq!(cells.len(), 2);
    assert!(cells[1].origin.y > 0.);
}

/// A component's `required property string title`, which has no value of its own,
/// reads as what the instance sets.
#[test]
fn required_properties_read_what_is_passed() {
    let text = "import QtQuick\n\nRectangle {\n    id: card\n    required property string title\n    Text { id: label; text: card.title }\n}\n";
    let doc = load(text);
    let eval = scene::Evaluator::new(&doc, None).with_override(
        doc.root(),
        "title",
        scene::PropValue::String("Featured".into()),
    );
    let label = doc.find_by_name("label").unwrap().id;
    assert_eq!(eval.text(label, "text").as_deref(), Some("Featured"));
}
