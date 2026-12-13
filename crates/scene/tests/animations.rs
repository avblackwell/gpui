//! Animation components: Property, Number and Color animations, Sequential and Parallel
//! groups, Pause, Property Action and Script Action load as non-visual items whose
//! target, values, duration, loops and easing are editable, and save unchanged.

use scene::{catalog, signals, Evaluator, Op, PropValue, SceneDocument};

const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: ball
        width: 40
        height: 40
        color: "#2d9cdb"
    }

    SequentialAnimation {
        id: bounce
        running: true
        loops: Animation.Infinite

        NumberAnimation {
            id: drop
            target: ball
            property: "y"
            to: 260
            duration: 600
            easing.type: Easing.OutBounce
        }

        PauseAnimation {
            id: rest
            duration: 200
        }

        ColorAnimation {
            id: tint
            target: ball
            property: "color"
            to: "#ff0000"
            duration: 300
        }

        ScriptAction {
            id: done
            script: console.log("bounced")
        }
    }
}
"##;

#[test]
fn animations_load_as_items_and_save_unchanged() {
    let loaded = SceneDocument::from_qml(FILE).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut doc = loaded.document;
    let ball = doc.find_by_name("ball").unwrap().id;
    let bounce = doc.find_by_name("bounce").unwrap();
    assert_eq!(bounce.children.len(), 4);
    assert_eq!(bounce.props.get("running"), Some(&PropValue::Bool(true)));
    let drop = doc.find_by_name("drop").unwrap().clone();
    assert_eq!(drop.props.get("target"), Some(&PropValue::ItemRef(ball)));
    assert_eq!(drop.props.get("to"), Some(&PropValue::Number(260.)));
    assert_eq!(
        drop.props.get("easing.type"),
        Some(&PropValue::Enum("Easing.OutBounce".into()))
    );
    assert!(matches!(
        doc.find_by_name("tint").unwrap().props.get("to"),
        Some(PropValue::Color(_))
    ));
    assert_eq!(doc.to_qml(), FILE);
    // They are left off the canvas.
    let eval = Evaluator::new(&doc, None);
    assert!(!eval.paint_order(doc.root()).contains(&bounce.id));
    assert_eq!(scene::diagnostics::check(&doc), vec![]);

    doc.apply(Op::SetProp {
        id: drop.id,
        state: None,
        prop: "easing.type".into(),
        value: Some(PropValue::Enum("Easing.InOutQuad".into())),
    })
    .unwrap();
    assert!(doc
        .to_qml()
        .contains("            easing.type: Easing.InOutQuad\n"));
}

#[test]
fn the_library_adds_animations_with_signals() {
    let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
    let component = catalog::component("NumberAnimation").unwrap();
    assert_eq!(component.group, "Animation");
    let root = doc.root();
    let (id, ops) = component.insert_ops(&doc, root, 1, 10., 10.);
    doc.apply_all(ops).unwrap();
    let item = doc.item(id).unwrap();
    assert!(!item.props.contains_key("x"));
    assert_eq!(
        item.props.get("property"),
        Some(&PropValue::String("x".into()))
    );
    let names = signals("NumberAnimation", Vec::<String>::new());
    assert!(names.contains(&"finished".to_string()));
}
