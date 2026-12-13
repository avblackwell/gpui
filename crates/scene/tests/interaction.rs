//! Mouse Area, Focus Scope and Flickable: their properties load as values the property
//! editor can change, qualified values such as `Qt.PointingHandCursor` save as written,
//! and a scrolled Flickable moves its content on the canvas.

use scene::{Evaluator, Op, PropValue, SceneDocument};

const FILE: &str = r#"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Flickable {
        id: flick
        width: 200
        height: 200
        contentHeight: 600
        contentY: 50
        flickableDirection: Flickable.VerticalFlick
        boundsBehavior: Flickable.StopAtBounds

        Rectangle {
            id: box
            x: 10
            y: 100
            width: 50
            height: 50
        }
    }

    MouseArea {
        id: area
        width: 100
        height: 100
        cursorShape: Qt.PointingHandCursor
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        drag.target: box
        drag.axis: Drag.XAxis
    }

    FocusScope {
        id: scope
        activeFocusOnTab: true
    }
}
"#;

#[test]
fn interaction_properties_load_and_save() {
    let loaded = SceneDocument::from_qml(FILE).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let mut doc = loaded.document;
    let area = doc.find_by_name("area").unwrap().clone();
    let box_id = doc.find_by_name("box").unwrap().id;
    assert_eq!(
        area.props.get("cursorShape"),
        Some(&PropValue::Enum("Qt.PointingHandCursor".into()))
    );
    assert_eq!(
        area.props.get("acceptedButtons"),
        Some(&PropValue::Enum("Qt.LeftButton | Qt.RightButton".into()))
    );
    assert_eq!(
        area.props.get("drag.target"),
        Some(&PropValue::ItemRef(box_id))
    );
    assert_eq!(
        area.props.get("drag.axis"),
        Some(&PropValue::Enum("Drag.XAxis".into()))
    );
    let flick = doc.find_by_name("flick").unwrap();
    assert_eq!(
        flick.props.get("flickableDirection"),
        Some(&PropValue::Enum("VerticalFlick".into()))
    );
    let scope = doc.find_by_name("scope").unwrap();
    assert_eq!(
        scope.props.get("activeFocusOnTab"),
        Some(&PropValue::Bool(true))
    );
    assert_eq!(doc.to_qml(), FILE);

    doc.apply(Op::SetProp {
        id: area.id,
        state: None,
        prop: "cursorShape".into(),
        value: Some(PropValue::Enum("Qt.IBeamCursor".into())),
    })
    .unwrap();
    assert!(doc
        .to_qml()
        .contains("        cursorShape: Qt.IBeamCursor\n"));
}

#[test]
fn a_scrolled_flickable_moves_its_content() {
    let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
    let box_id = doc.find_by_name("box").unwrap().id;
    let flick = doc.find_by_name("flick").unwrap().id;
    let rect = Evaluator::new(&doc, None).scene_rect(box_id);
    assert_eq!((rect.origin.x, rect.origin.y), (10., 50.));
    doc.apply(Op::SetProp {
        id: flick,
        state: None,
        prop: "contentY".into(),
        value: Some(PropValue::Number(0.)),
    })
    .unwrap();
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.scene_rect(box_id).origin.y, 100.);
    // The item's own position is unchanged.
    assert_eq!(eval.geometry(box_id).origin.y, 100.);
}
