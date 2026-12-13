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

/// A hand-written Image with no size is as big as its picture, or its `sourceSize`.
#[test]
fn an_image_without_a_size_takes_its_pictures() {
    struct Pictures;
    impl scene::eval::TextMeasure for Pictures {
        fn measure(&self, text: &str, font: &scene::eval::Font, wrap: Option<f64>) -> scene::Vec2 {
            scene::eval::ApproximateMeasure.measure(text, font, wrap)
        }
        fn image_size(&self, source: &str) -> Option<scene::Vec2> {
            (source == "images/flame.png").then_some(scene::Vec2 { x: 48., y: 32. })
        }
    }
    let text = "import QtQuick\n\nItem {\n    Image { id: plain; source: \"images/flame.png\" }\n    Image { id: both; source: \"images/flame.png\"; sourceSize.width: 96; sourceSize.height: 96 }\n    Image { id: wide; source: \"images/flame.png\"; sourceSize.width: 96 }\n    Image { id: missing; source: \"nothing.png\" }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    let eval = scene::Evaluator::with_measure(&doc, None, &Pictures);
    let size = |name: &str| eval.geometry(doc.find_by_name(name).unwrap().id).size;
    assert_eq!(size("plain"), scene::Vec2 { x: 48., y: 32. });
    assert_eq!(size("both"), scene::Vec2 { x: 96., y: 96. });
    assert_eq!(size("wide"), scene::Vec2 { x: 96., y: 64. });
    assert_eq!(size("missing"), scene::Vec2 { x: 0., y: 0. });
}
