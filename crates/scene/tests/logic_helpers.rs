//! Logic helpers: And, Or and Not, the mappers and Bidirectional Binding load, compute
//! their outputs for bindings, are left off the canvas and save unchanged.

use scene::catalog;
use scene::logic_helper::{outputs, LOGIC_HELPER_MODULE};
use scene::{Evaluator, Op, PropValue, SceneDocument};

const FILE: &str = r##"import QtQuick
import QtQuick.Studio.LogicHelper

Rectangle {
    id: root
    width: 200
    height: 100

    Rectangle {
        id: card
        width: range.output
        height: 40
        visible: both.output
        opacity: clamp.outOfRange ? 0.5 : 1
    }

    Text {
        id: label
        text: format.text
    }

    AndOperator {
        id: both
        input01: true
        input02: neither.output
    }

    NotOperator {
        id: neither
        input: false
    }

    RangeMapper {
        id: range
        input: 5
        inputMaximum: 10
        outputMinimum: 20
        outputMaximum: 120
    }

    MinMaxMapper {
        id: clamp
        input: 140
        maximum: 100
    }

    StringMapper {
        id: format
        input: 3.14159
        decimals: 1
    }

    BidirectionalBinding {
        id: sync
        target01: card
        property01: "width"
        target02: label
        property02: "width"
    }
}
"##;

fn load() -> SceneDocument {
    let loaded = SceneDocument::from_qml(FILE).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

#[test]
fn outputs_follow_inputs() {
    let doc = load();
    let id = |name| doc.find_by_name(name).unwrap().id;
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.bool(id("neither"), "output"), Some(true));
    assert_eq!(eval.bool(id("both"), "output"), Some(true));
    assert_eq!(eval.bool(id("card"), "visible"), Some(true));
    // 5 of 0..10 is halfway through 20..120.
    assert_eq!(eval.number(id("card"), "width"), Some(70.));
    assert_eq!(eval.number(id("clamp"), "output"), Some(100.));
    assert_eq!(eval.bool(id("clamp"), "aboveMaximum"), Some(true));
    assert_eq!(eval.bool(id("clamp"), "belowMinimum"), Some(false));
    assert_eq!(eval.number(id("card"), "opacity"), Some(0.5));
    assert_eq!(eval.text(id("label"), "text").as_deref(), Some("3.1"));
    assert_eq!(outputs("MinMaxMapper").len(), 4);
}

#[test]
fn changing_an_input_changes_the_output() {
    let mut doc = load();
    let neither = doc.find_by_name("neither").unwrap().id;
    let card = doc.find_by_name("card").unwrap().id;
    doc.apply(Op::SetProp {
        id: neither,
        state: None,
        prop: "input".into(),
        value: Some(PropValue::Bool(true)),
    })
    .unwrap();
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.bool(card, "visible"), Some(false));
}

#[test]
fn helpers_are_not_drawn_and_save_unchanged() {
    let doc = load();
    let root = doc.root();
    let eval = Evaluator::new(&doc, None);
    let drawn: Vec<String> = eval
        .paint_order(root)
        .into_iter()
        .map(|id| doc.item(id).unwrap().name.clone())
        .collect();
    assert_eq!(drawn, ["card", "label"]);
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn the_library_adds_helpers_with_their_import_and_no_position() {
    let doc = SceneDocument::from_qml("import QtQuick\n\nItem {\n    id: root\n}\n")
        .unwrap()
        .document;
    let component = catalog::component("OrOperator").unwrap();
    assert_eq!(component.group, "Logic Helpers");
    let (id, ops) = component.insert_ops(&doc, doc.root(), 0, 10., 10.);
    let mut doc = doc;
    for op in ops {
        doc.apply(op).unwrap();
    }
    assert!(doc.has_import(LOGIC_HELPER_MODULE));
    let item = doc.item(id).unwrap();
    assert_eq!(item.name, "orOperator1");
    assert!(!item.props.contains_key("x"));
    assert!(doc
        .to_qml()
        .contains("    OrOperator {\n        id: orOperator1\n    }"));
}
