//! What a component offers its instances: its root's custom properties, and the state
//! its `when` conditions pick.

use scene::components::{component_type, running_state};
use scene::{Evaluator, PropKind, PropValue, SceneDocument};

const CHECK_BOX: &str = "import QtQuick\n\nItem {\n    id: control\n    width: 160\n    height: 40\n\n    property bool checked: true\n    property string text: qsTr(\"Check Box\")\n    property real level: 0.5\n    property color tint: \"#047eff\"\n\n    Rectangle {\n        id: mark\n        width: 12\n        height: 12\n        color: control.tint\n    }\n\n    states: [\n        State {\n            name: \"unchecked\"\n            when: !control.checked\n            PropertyChanges {\n                target: mark\n                visible: false\n            }\n        }\n    ]\n}\n";

#[test]
fn custom_properties_are_the_components_interface() {
    let file = SceneDocument::from_qml(CHECK_BOX).unwrap().document;
    let info = component_type("CustomCheckBox", &file);
    let spec = |name: &str| info.prop(name).unwrap_or_else(|| panic!("no {name}"));
    assert_eq!(spec("checked").kind, PropKind::Bool);
    assert_eq!(spec("checked").default, PropValue::Bool(true));
    assert_eq!(spec("text").kind, PropKind::String);
    assert_eq!(spec("text").default, PropValue::String("Check Box".into()));
    assert_eq!(spec("level").default, PropValue::Number(0.5));
    assert_eq!(spec("tint").kind, PropKind::Color);
    assert_eq!(spec("checked").group, "Component");
}

#[test]
fn when_conditions_pick_the_running_state() {
    let file = SceneDocument::from_qml(CHECK_BOX).unwrap().document;
    let root = file.root();
    let mark = file.find_by_name("mark").unwrap().id;
    assert_eq!(running_state(&Evaluator::new(&file, None)), None);
    let unchecked =
        Evaluator::new(&file, None).with_override(root, "checked", PropValue::Bool(false));
    let state = running_state(&unchecked);
    assert_eq!(
        state.and_then(|s| file.state(s)).map(|s| s.name.as_str()),
        Some("unchecked")
    );
    let shown = Evaluator::new(&file, state).with_override(root, "checked", PropValue::Bool(false));
    assert!(!shown.visible(mark));
}
