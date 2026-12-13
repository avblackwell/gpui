//! The Issues view's checks: unknown names in bindings and unknown types,
//! with no false alarms on files that are fine.

use scene::diagnostics::{check, Severity};
use scene::{sample, SceneDocument};

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

#[test]
fn good_files_have_no_issues() {
    let sample = sample::screen01();
    assert_eq!(check(&sample), vec![]);
    let dashboard = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/dashboard/dashboard.qml"
    ))
    .unwrap();
    assert_eq!(check(&load(&dashboard)), vec![]);
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    property real ratio: 0.5
    width: 200
    height: width * ratio
    color: Qt.rgba(1, 0, 0, 1)

    Text {
        id: label
        anchors.centerIn: parent
        text: qsTr("Hi") + root.width + Math.round(ratio)
        horizontalAlignment: Text.AlignHCenter
        visible: parent.width > 100 && !isNaN(height)
    }

    MouseArea {
        anchors.fill: parent
        onClicked: { undefinedThing.go() }
    }
}
"#,
    );
    assert_eq!(check(&doc), vec![]);
}

#[test]
fn problems_are_found_with_their_items() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 200
    height: missing * 2

    Rectangle {
        id: box
        width: other.width
        anchors.left: nowhere.right
    }

    Gizmo {
        id: gizmo
    }

    Timer {
        interval: 100
    }
}
"#,
    );
    let issues = check(&doc);
    let messages: Vec<&str> = issues.iter().map(|d| d.message.as_str()).collect();
    assert!(
        messages.contains(&"root.height: missing is not defined."),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"box.width: other is not defined."),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"box.anchors.left: nowhere is not defined."),
        "{messages:?}"
    );
    let unknown = issues.iter().find(|d| d.message.contains("Gizmo")).unwrap();
    assert_eq!(unknown.severity, Severity::Warning);
    assert_eq!(unknown.item, Some(doc.root()));
    assert!(
        !messages.iter().any(|m| m.contains("Timer")),
        "{messages:?}"
    );
    // Errors come before warnings.
    assert_eq!(issues.last().unwrap().severity, Severity::Warning);
    let root = doc.root();
    assert!(issues.iter().any(|d| d.item == Some(root)));
}

/// Popups and input handlers draw nothing until used, so they are not reported as
/// objects the 2D view leaves out.
#[test]
fn popups_and_handlers_are_not_reported() {
    let doc = load(
        "import QtQuick\nimport QtQuick.Controls as C\n\nItem {\n    C.Popup { width: 100 }\n    C.Dialog { title: \"Confirm\" }\n    C.Menu {\n        C.MenuItem { text: \"Cut\" }\n    }\n    C.ToolTip { text: \"Hint\" }\n    TapHandler { onTapped: console.log(\"tap\") }\n}\n",
    );
    assert_eq!(check(&doc), vec![]);
    let doc = load("import QtQuick\n\nItem {\n    Gizmo {}\n}\n");
    assert_eq!(check(&doc).len(), 1);
}

/// Ids of objects kept as code, and functions declared in items, are names bindings may
/// read.
#[test]
fn names_declared_in_kept_code_are_defined() {
    let doc = load(
        "import QtQuick\n\nItem {\n    width: internal.size\n    QtObject {\n        id: internal\n        property real size: 10\n    }\n    HoverHandler { id: mouse }\n    Rectangle {\n        color: mouse.hovered ? \"red\" : \"blue\"\n        function label(n) { return \"#\" + n }\n        Text { text: parent.label(1) + toText(2) }\n    }\n    function toText(n) { return String(n) }\n}\n",
    );
    assert_eq!(check(&doc), vec![]);
    let doc = load("import QtQuick\n\nItem {\n    width: nothing.size\n}\n");
    assert_eq!(check(&doc).len(), 1);
}
