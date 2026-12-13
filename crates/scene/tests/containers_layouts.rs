//! Container controls keep their content inside their padding, Groups and containers
//! size to their children, and GridLayout places children by row, column and span, with
//! margins, flowing either way.

use scene::{Evaluator, SceneDocument, Vec2};

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

#[test]
fn containers_keep_content_inside_their_padding() {
    let doc = load(
        r#"import QtQuick
import QtQuick.Controls
import QtQuick.Studio.Components

Item {
    id: root
    width: 400
    height: 400

    Pane {
        id: pane
        width: 200
        height: 100
        Rectangle { id: fill; anchors.fill: parent }
        Rectangle { id: corner; width: 10; height: 10 }
    }

    Frame {
        id: frame
        y: 150
        Rectangle { id: inFrame; width: 50; height: 30 }
    }

    GroupBox {
        id: box
        y: 250
        title: "Options"
        Rectangle { id: inBox; width: 50; height: 30 }
    }

    GroupItem {
        id: group
        x: 300
        Rectangle { id: a; width: 20; height: 20 }
        Rectangle { id: b; x: 30; y: 40; width: 20; height: 20 }
    }
}
"#,
    );
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    // anchors.fill: parent fills the pane's content area, inside 12 of padding.
    let fill = eval.scene_rect(id("fill"));
    assert_eq!((fill.origin.x, fill.origin.y), (12., 12.));
    assert_eq!(fill.size, Vec2 { x: 176., y: 76. });
    let corner = eval.scene_rect(id("corner"));
    assert_eq!((corner.origin.x, corner.origin.y), (12., 12.));
    // A frame without a size wraps its content and padding.
    assert_eq!(eval.geometry(id("frame")).size, Vec2 { x: 74., y: 54. });
    // A group box's title sits above its content.
    let content = eval.scene_rect(id("inBox"));
    assert_eq!(content.origin.y, 250. + 12. + 18. + 6.);
    assert_eq!(eval.geometry(id("box")).size.y, 30. + 12. + 18. + 6. + 12.);
    // A Group is as big as its children reach.
    assert_eq!(eval.geometry(id("group")).size, Vec2 { x: 50., y: 60. });
}

#[test]
fn grid_layouts_place_by_row_column_and_span_with_margins() {
    let doc = load(
        r#"import QtQuick
import QtQuick.Layouts

GridLayout {
    id: grid
    width: 300
    height: 200
    columns: 3
    columnSpacing: 0
    rowSpacing: 0

    Rectangle { id: wide; Layout.columnSpan: 2; Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredHeight: 100 }
    Rectangle { id: tall; Layout.rowSpan: 2; Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: 100 }
    Rectangle { id: next; Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 10; Layout.preferredWidth: 80; Layout.preferredHeight: 80 }
    Rectangle { id: placed; Layout.row: 1; Layout.column: 1; Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: 100; Layout.preferredHeight: 100 }
}
"#,
    );
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let rect = |n: &str| eval.geometry(id(n));
    // Three equal columns of 100 and two rows of 100.
    assert_eq!(rect("wide").origin.x, 0.);
    assert_eq!(rect("wide").size, Vec2 { x: 200., y: 100. });
    assert_eq!((rect("tall").origin.x, rect("tall").origin.y), (200., 0.));
    assert_eq!(rect("tall").size.y, 200.);
    // The next free cell is row 1, column 0, inside its margins.
    assert_eq!((rect("next").origin.x, rect("next").origin.y), (10., 110.));
    assert_eq!(rect("next").size, Vec2 { x: 80., y: 80. });
    assert_eq!(
        (rect("placed").origin.x, rect("placed").origin.y),
        (100., 100.)
    );
}

#[test]
fn grids_flow_top_to_bottom() {
    let doc = load(
        r#"import QtQuick
import QtQuick.Layouts

GridLayout {
    id: grid
    rows: 2
    flow: GridLayout.TopToBottom
    rowSpacing: 0
    columnSpacing: 0

    Rectangle { id: a; implicitWidth: 10; implicitHeight: 10 }
    Rectangle { id: b; implicitWidth: 10; implicitHeight: 10 }
    Rectangle { id: c; implicitWidth: 10; implicitHeight: 10 }
}
"#,
    );
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let at = |n: &str| {
        let g = eval.geometry(id(n));
        (g.origin.x, g.origin.y)
    };
    assert_eq!(at("a"), (0., 0.));
    assert_eq!(at("b"), (0., 10.));
    assert_eq!(at("c"), (10., 0.));
}

/// A Flow places its children side by side and wraps them at its width, and so do a
/// Repeater's delegates inside it.
#[test]
fn flows_wrap_at_their_width() {
    let doc = load(
        r#"import QtQuick

Item {
    width: 400
    height: 300
    Flow {
        id: flow
        width: 100
        spacing: 10
        Rectangle { id: a; width: 40; height: 20 }
        Rectangle { id: b; width: 40; height: 30 }
        Rectangle { id: c; width: 40; height: 20 }
    }
    Flow {
        id: tags
        x: 200
        width: 100
        spacing: 5
        Repeater {
            id: repeater
            model: 3
            Rectangle { width: 60; height: 10 }
        }
    }
}
"#,
    );
    let eval = Evaluator::new(&doc, None);
    let at = |name: &str| {
        let g = eval.geometry(doc.find_by_name(name).unwrap().id);
        (g.origin.x, g.origin.y)
    };
    assert_eq!(at("a"), (0., 0.));
    assert_eq!(at("b"), (50., 0.));
    assert_eq!(at("c"), (0., 40.));
    let flow = eval.geometry(doc.find_by_name("flow").unwrap().id);
    assert_eq!(flow.size, Vec2 { x: 100., y: 60. });
    let cells: Vec<(f64, f64)> = eval
        .repeater_cells(doc.find_by_name("repeater").unwrap().id)
        .iter()
        .map(|c| (c.origin.x, c.origin.y))
        .collect();
    assert_eq!(cells, [(0., 0.), (0., 15.), (0., 30.)]);
}
