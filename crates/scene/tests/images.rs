//! Image, AnimatedImage and BorderImage properties read and save as Qt writes them.

use scene::{PropValue, SceneDocument, Vec2};

const FILE: &str = r##"import QtQuick

Item {
    Image {
        id: picture
        source: "a.png"
        fillMode: Image.TileHorizontally
        horizontalAlignment: Image.AlignLeft
        mirror: true
        sourceSize: Qt.size(64, 32)
    }
    AnimatedImage {
        id: anim
        source: "a.gif"
        playing: false
        currentFrame: 2
        speed: 1.5
    }
    BorderImage {
        id: frame
        source: "b.png"
        border.left: 10
        border.right: 12
        horizontalTileMode: BorderImage.Round
        verticalTileMode: BorderImage.Repeat
    }
}
"##;

#[test]
fn image_properties_round_trip() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let prop = |n: &str, p: &str| doc.find_by_name(n).unwrap().props.get(p).cloned();
    assert_eq!(
        prop("picture", "fillMode"),
        Some(PropValue::Enum("TileHorizontally".into()))
    );
    assert_eq!(prop("picture", "mirror"), Some(PropValue::Bool(true)));
    assert_eq!(
        prop("picture", "sourceSize"),
        Some(PropValue::Size(Vec2 { x: 64., y: 32. }))
    );
    assert_eq!(prop("anim", "currentFrame"), Some(PropValue::Int(2)));
    assert_eq!(prop("anim", "speed"), Some(PropValue::Number(1.5)));
    assert_eq!(
        prop("frame", "horizontalTileMode"),
        Some(PropValue::Enum("Round".into()))
    );
    assert_eq!(prop("frame", "border.right"), Some(PropValue::Int(12)));

    let qml = doc.to_qml();
    for line in [
        "fillMode: Image.TileHorizontally",
        "horizontalAlignment: Image.AlignLeft",
        "sourceSize: Qt.size(64, 32)",
        "currentFrame: 2",
        "horizontalTileMode: BorderImage.Round",
        "verticalTileMode: BorderImage.Repeat",
    ] {
        assert!(qml.contains(line), "{line} missing from\n{qml}");
    }
}
