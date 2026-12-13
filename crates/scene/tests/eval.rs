//! Evaluating bindings, anchors and layouts from QML files.

use scene::eval::ApproximateMeasure;
use scene::{Evaluator, ItemId, Rect, Rgba, SceneDocument, Value, Vec2};

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).expect("valid qml").document
}

fn id(doc: &SceneDocument, name: &str) -> ItemId {
    doc.find_by_name(name).expect("item exists").id
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        origin: Vec2 { x, y },
        size: Vec2 { x: w, y: h },
    }
}

#[test]
fn evaluates_text_and_references() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    property bool busy: true
    property string who: "Ada"
    Text {
        id: welcome
        text: qsTr("Welcome")
    }
    Text {
        id: greeting
        text: qsTr("Hello %1").arg(root.who) + "!"
        color: root.busy ? "steelblue" : "#000000"
        font.pixelSize: welcome.font.pixelSize * 2
    }
    Rectangle {
        id: half
        width: parent.width / 2
        height: Math.max(10, root.height - 290)
        color: Qt.rgba(1, 0, 0, 1)
        opacity: busy ? 0.5 : 1
    }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    assert_eq!(
        eval.text(id(&doc, "welcome"), "text").as_deref(),
        Some("Welcome")
    );
    let greeting = id(&doc, "greeting");
    assert_eq!(eval.text(greeting, "text").as_deref(), Some("Hello Ada!"));
    assert_eq!(eval.color(greeting, "color"), Some(Rgba::rgb(0x4682b4)));
    assert_eq!(eval.number(greeting, "font.pixelSize"), Some(28.));
    let half = id(&doc, "half");
    assert_eq!(eval.number(half, "width"), Some(200.));
    assert_eq!(eval.number(half, "height"), Some(10.));
    assert_eq!(eval.color(half, "color"), Some(Rgba::rgb(0xff0000)));
    assert_eq!(eval.number(half, "opacity"), Some(0.5));
}

#[test]
fn binding_loops_read_as_undefined() {
    let doc = load(
        r##"
import QtQuick

Item {
    id: root
    width: height
    height: width
    Text {
        id: label
        text: unknownThing.value
    }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    let root = doc.root();
    assert_eq!(eval.geometry(root).size, Vec2 { x: 0., y: 0. });
    assert_eq!(
        eval.value(id(&doc, "label"), "text"),
        Value::String("Text".into())
    );
}

#[test]
fn anchors_place_items() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    Rectangle {
        id: header
        height: 40
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 10
    }
    Rectangle {
        id: body
        anchors {
            top: header.bottom
            bottom: parent.bottom
            left: parent.left
            right: parent.horizontalCenter
            topMargin: 5
        }
    }
    Rectangle {
        id: badge
        width: 20
        height: 20
        anchors.centerIn: parent
    }
    Item {
        id: fill
        anchors.fill: parent
        anchors.rightMargin: 100
        Rectangle {
            id: corner
            width: 10
            height: 10
            anchors.right: parent.right
            anchors.bottom: parent.bottom
        }
    }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.geometry(id(&doc, "header")), rect(10., 10., 380., 40.));
    assert_eq!(eval.geometry(id(&doc, "body")), rect(0., 55., 200., 245.));
    assert_eq!(eval.geometry(id(&doc, "badge")), rect(190., 140., 20., 20.));
    assert_eq!(eval.geometry(id(&doc, "fill")), rect(0., 0., 300., 300.));
    assert_eq!(
        eval.geometry(id(&doc, "corner")),
        rect(290., 290., 10., 10.)
    );
    assert_eq!(
        eval.scene_rect(id(&doc, "corner")),
        rect(290., 290., 10., 10.)
    );
}

#[test]
fn positioners_and_layouts_arrange_children() {
    let doc = load(
        r##"
import QtQuick
import QtQuick.Layouts

Item {
    id: root
    width: 400
    height: 300
    Column {
        id: column
        spacing: 10
        Rectangle { id: a; width: 50; height: 20 }
        Rectangle { id: hidden; width: 50; height: 20; visible: false }
        Rectangle { id: b; x: 7; width: 80; height: 30 }
    }
    Row {
        id: row
        y: 100
        spacing: 4
        Rectangle { id: c; width: 10; height: 10 }
        Rectangle { id: d; width: 20; height: 30 }
    }
    RowLayout {
        id: layout
        y: 200
        width: 400
        height: 50
        Rectangle { id: fixed; Layout.preferredWidth: 100; height: 20 }
        Rectangle { id: grow; Layout.fillWidth: true; Layout.fillHeight: true }
    }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.geometry(id(&doc, "a")), rect(0., 0., 50., 20.));
    assert_eq!(eval.geometry(id(&doc, "b")), rect(7., 30., 80., 30.));
    assert_eq!(eval.geometry(id(&doc, "column")), rect(0., 0., 80., 60.));
    assert_eq!(eval.geometry(id(&doc, "c")), rect(0., 0., 10., 10.));
    assert_eq!(eval.geometry(id(&doc, "d")), rect(14., 0., 20., 30.));
    assert_eq!(eval.geometry(id(&doc, "row")), rect(0., 100., 34., 30.));
    assert_eq!(eval.geometry(id(&doc, "fixed")), rect(0., 15., 100., 20.));
    assert_eq!(eval.geometry(id(&doc, "grow")), rect(105., 0., 295., 50.));
}

#[test]
fn text_sizes_itself_and_wraps() {
    let doc = load(
        r##"
import QtQuick

Item {
    width: 400
    height: 300
    Text {
        id: plain
        text: "abcd"
        font.pixelSize: 20
    }
    Text {
        id: wrapped
        width: 22
        text: "abcd"
        font.pixelSize: 20
        wrapMode: Text.WordWrap
    }
}
"##,
    );
    let eval = Evaluator::with_measure(&doc, None, &ApproximateMeasure);
    // 4 characters at 0.55 em, one 24px line.
    assert_eq!(
        eval.geometry(id(&doc, "plain")).size,
        Vec2 { x: 44., y: 24. }
    );
    assert_eq!(
        eval.geometry(id(&doc, "wrapped")).size,
        Vec2 { x: 22., y: 48. }
    );
}

#[test]
fn z_orders_children_and_gradients_read() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 100
    height: 100
    gradient: Gradient {
        orientation: Gradient.Horizontal
        GradientStop { position: 1.0; color: "white" }
        GradientStop { position: 0.0; color: "red" }
    }
    Rectangle { id: top; z: 2 }
    Rectangle { id: middle }
    Rectangle { id: bottom; z: -1 }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    let root = doc.root();
    assert_eq!(
        eval.paint_order(root),
        vec![id(&doc, "bottom"), id(&doc, "middle"), id(&doc, "top")]
    );
    let (horizontal, stops) = eval.gradient(root).expect("gradient");
    assert!(horizontal);
    assert_eq!(
        stops,
        vec![(0., Rgba::rgb(0xff0000)), (1., Rgba::rgb(0xffffff))]
    );
}

#[test]
fn states_override_bindings() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 100
    height: 100
    Rectangle {
        id: box
        width: parent.width / 4
        height: 10
    }
    states: [
        State {
            name: "wide"
            PropertyChanges {
                target: box
                width: parent.width
            }
        }
    ]
}
"##,
    );
    let wide = doc.states()[0].id;
    let base = Evaluator::new(&doc, None);
    let in_state = Evaluator::new(&doc, Some(wide));
    let item = id(&doc, "box");
    assert_eq!(base.number(item, "width"), Some(25.));
    assert_eq!(in_state.number(item, "width"), Some(100.));
}

#[test]
fn column_children_can_follow_the_column_width() {
    let doc = load(
        r##"
import QtQuick

Item {
    width: 400
    height: 300
    Column {
        id: list
        width: 300
        spacing: 8
        Rectangle { id: first; width: parent.width; height: 36 }
        Rectangle { id: second; width: parent.width; height: 36 }
    }
}
"##,
    );
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.geometry(id(&doc, "first")), rect(0., 0., 300., 36.));
    assert_eq!(eval.geometry(id(&doc, "second")), rect(0., 44., 300., 36.));
    assert_eq!(eval.geometry(id(&doc, "list")), rect(0., 0., 300., 80.));
}

#[test]
fn extended_states_inherit_changes() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 100
    height: 100
    Rectangle {
        id: box
        width: 10
        height: 10
    }
    states: [
        State {
            name: "wide"
            PropertyChanges {
                target: box
                width: 80
            }
        },
        State {
            name: "tall"
            extend: "wide"
            PropertyChanges {
                target: box
                height: 90
            }
        }
    ]
}
"##,
    );
    let tall = doc.states().iter().find(|s| s.name == "tall").unwrap().id;
    let eval = Evaluator::new(&doc, Some(tall));
    assert_eq!(eval.geometry(id(&doc, "box")), rect(0., 0., 80., 90.));
}

#[test]
fn overrides_preview_the_root_at_another_size() {
    let doc = load(
        r##"
import QtQuick

Rectangle {
    id: root
    width: 640
    height: 480
    Rectangle {
        id: panel
        anchors.right: parent.right
        width: parent.width / 4
        height: 10
    }
}
"##,
    );
    let root = id(&doc, "root");
    let panel = id(&doc, "panel");
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.geometry(panel), rect(480., 0., 160., 10.));
    let eval = Evaluator::new(&doc, None)
        .with_override(root, "width", scene::PropValue::Number(320.))
        .with_override(root, "height", scene::PropValue::Number(200.));
    assert_eq!(eval.geometry(root).size, Vec2 { x: 320., y: 200. });
    assert_eq!(eval.geometry(panel), rect(240., 0., 80., 10.));
    // The document itself is unchanged.
    assert_eq!(
        doc.item(root).unwrap().props.get("width"),
        Some(&scene::PropValue::Number(640.))
    );
}

#[test]
fn a_border_color_alone_draws_a_one_pixel_border_like_qt() {
    let doc = load(
        "import QtQuick\n\nItem {\n    Rectangle { id: plain }\n    Rectangle { id: colored; border.color: \"red\" }\n    Rectangle { id: wide; border.width: 4 }\n    Rectangle { id: none; border.color: \"red\"; border.width: 0 }\n}\n",
    );
    let eval = Evaluator::new(&doc, None);
    let width = |name: &str| eval.border_width(id(&doc, name));
    assert_eq!(width("plain"), 0.);
    assert_eq!(width("colored"), 1.);
    assert_eq!(width("wide"), 4.);
    assert_eq!(width("none"), 0.);
}

/// `palette.window` and the other roles read the Basic style's colors, and are not
/// reported as undefined.
#[test]
fn palette_roles_have_the_basic_colors() {
    let doc = load("import QtQuick\n\nRectangle {\n    id: root\n    color: palette.window\n    Text {\n        id: label\n        color: root.palette.highlight\n    }\n}\n");
    let eval = Evaluator::new(&doc, None);
    assert_eq!(eval.color(id(&doc, "root"), "color"), Some(Rgba::rgb(0xffffff)));
    assert_eq!(eval.value(id(&doc, "label"), "color").to_color(), Some(Rgba::rgb(0x0066ff)));
    assert!(eval.unresolved_names(id(&doc, "root"), "palette.window").is_empty());
    assert!(scene::diagnostics::check(&doc).is_empty());
}

/// A form that leaves its size to its parent is shown at 640 x 480 on the canvas; one
/// with a size, or sized by its content, keeps its own.
#[test]
fn unsized_forms_get_a_default_size() {
    let form = load("import QtQuick\n\nItem {\n    Rectangle {\n        id: content\n        anchors.left: parent.left\n        anchors.right: parent.right\n        height: 40\n    }\n}\n");
    let eval = Evaluator::new(&form, None).with_default_root_size();
    let root = eval.geometry(form.root());
    assert_eq!((root.size.x, root.size.y), (640., 480.));
    assert_eq!(eval.geometry(id(&form, "content")).size.x, 640.);
    // The document is unchanged.
    assert!(form.item(form.root()).unwrap().props.get("width").is_none());

    let sized = load("import QtQuick\n\nItem {\n    width: 100\n    height: 50\n    Rectangle { anchors.fill: parent }\n}\n");
    let eval = Evaluator::new(&sized, None).with_default_root_size();
    assert_eq!(eval.geometry(sized.root()).size, Vec2 { x: 100., y: 50. });

    let by_content = load("import QtQuick\n\nColumn {\n    Rectangle { width: 30; height: 20 }\n}\n");
    let eval = Evaluator::new(&by_content, None).with_default_root_size();
    assert_eq!(eval.geometry(by_content.root()).size, Vec2 { x: 30., y: 20. });
}
