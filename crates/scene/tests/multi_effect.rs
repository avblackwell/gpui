//! 2D effects: the editor no longer adds or draws `MultiEffect`s, but files that use one,
//! next to an item or as a component's root, still open and save unchanged.

use scene::SceneDocument;

fn round_trips(text: &str) {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.document.to_qml(), text);
}

#[test]
fn files_with_multi_effects_save_unchanged() {
    round_trips(
        r##"import QtQuick
import QtQuick.Effects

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
        visible: false
        color: "#2d9cdb"
    }

    MultiEffect {
        id: cardEffect1
        source: card
        anchors.fill: card
        shadowEnabled: true
        shadowBlur: 0.5
        shadowColor: "#000000"
        blurEnabled: true
        blur: 0.6
        maskEnabled: true
        maskSource: card
        colorization: 1
        colorizationColor: "#2d9cdb"
    }
}
"##,
    );
}

#[test]
fn effect_components_still_open() {
    // What the Effect Composer used to save.
    round_trips(
        "// Made with the Effect Composer.\nimport QtQuick\nimport QtQuick.Effects\n\nMultiEffect {\n    blurEnabled: true\n    blur: 1\n    Behavior on blur { NumberAnimation {} }\n}\n",
    );
}
