//! Merge File with Template: the file's look laid over the template's structure.

use scene::SceneDocument;

const DESIGN: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 60
    color: "#222222"

    Rectangle {
        id: background
        width: 200
        height: 60
        color: "#ff5500"
        radius: 12
    }

    Text {
        id: label
        color: "#ffffff"
        text: "Buy now"
        font.pixelSize: 20
    }

    Image {
        id: icon
        x: 160
        y: 20
        source: "cart.png"
    }
}
"##;

const TEMPLATE: &str = r##"import QtQuick

Item {
    id: control
    width: 160
    height: 48

    Rectangle {
        id: background
        anchors.fill: parent
        color: "#047eff"
        radius: 4
    }

    Text {
        id: label
        anchors.centerIn: parent
        color: "#000000"
        text: "Button"
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
    }

    states: [
        State {
            name: "pressed"
            when: mouseArea.pressed

            PropertyChanges {
                target: background
                color: "#0060c0"
            }
        }
    ]
}
"##;

#[test]
fn the_template_keeps_its_structure_and_takes_the_files_look() {
    let design = SceneDocument::from_qml(DESIGN).unwrap().document;
    let merged = design.merged_with_template(TEMPLATE).unwrap();
    let doc = SceneDocument::from_qml(&merged).unwrap().document;
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(&*root.type_name, "Item");
    assert_eq!(root.name, "control");
    let names: Vec<&str> = root
        .children
        .iter()
        .map(|id| doc.item(*id).unwrap().name.as_str())
        .collect();
    assert_eq!(names, ["background", "label", "mouseArea", "icon"]);
    // The look comes from the file, the anchors and states from the template.
    assert!(merged.contains("width: 200"), "{merged}");
    assert!(merged.contains("color: \"#ff5500\""), "{merged}");
    assert!(merged.contains("radius: 12"), "{merged}");
    assert!(merged.contains("text: \"Buy now\""), "{merged}");
    assert!(merged.contains("font.pixelSize: 20"), "{merged}");
    assert!(merged.contains("anchors.centerIn: parent"), "{merged}");
    assert!(merged.contains("when: mouseArea.pressed"), "{merged}");
    assert!(merged.contains("color: \"#0060c0\""), "{merged}");
    assert!(merged.contains("source: \"cart.png\""), "{merged}");
    assert!(
        !merged.contains("#222222"),
        "an Item has no color: {merged}"
    );
    assert!(design.merged_with_template("Item {").is_err());
}
