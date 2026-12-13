//! A PathView's path: read, laid out, edited and written back.

use scene::view_path::{HandleKind, PathSegment};
use scene::{Op, SceneDocument};

const FILE: &str = "import QtQuick\n\nItem {\n    PathView {\n        id: view\n        width: 250\n        height: 250\n        path: Path {\n            startX: 120\n            startY: 100\n            PathQuad { x: 120; y: 25; controlX: 260; controlY: 75 }\n            PathQuad { x: 120; y: 100; controlX: -20; controlY: 75 }\n        }\n    }\n}\n";

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

#[test]
fn a_path_of_lines_and_curves_is_read_and_written_back_unchanged() {
    let doc = load(FILE);
    let view = doc.find_by_name("view").unwrap().id;
    let path = doc.view_path(view).expect("read");
    assert_eq!((path.start_x, path.start_y), (120., 100.));
    assert_eq!(path.segments.len(), 2);
    assert!(path.closed());
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn paths_with_bindings_or_other_elements_stay_text() {
    for path in [
        "Path { startX: parent.width / 2; PathLine { x: 10; y: 10 } }",
        "Path { startX: 0; PathArc { x: 10; y: 10; radiusX: 5; radiusY: 5 } }",
        "Path { startX: 0; PathAttribute { name: \"s\"; value: 1 } PathLine { x: 1; y: 1 } }",
    ] {
        let text = format!("import QtQuick\n\nItem {{\n    PathView {{\n        id: view\n        path: {path}\n    }}\n}}\n");
        let doc = load(&text);
        let view = doc.find_by_name("view").unwrap().id;
        assert!(doc.view_path(view).is_none(), "{path}");
        assert_eq!(doc.to_qml(), text);
    }
}

#[test]
fn delegates_spread_evenly_by_length_from_the_start() {
    let doc = load(
        "import QtQuick\n\nItem {\n    PathView {\n        id: view\n        path: Path {\n            startX: 0\n            startY: 0\n            PathLine { x: 100; y: 0 }\n            PathLine { x: 100; y: 100 }\n        }\n    }\n}\n",
    );
    let view = doc.find_by_name("view").unwrap().id;
    let path = doc.view_path(view).unwrap();
    let at = path.item_positions(4);
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    assert!(close(at[0], (0., 0.)));
    assert!(close(at[1], (50., 0.)));
    assert!(close(at[2], (100., 0.)));
    assert!(close(at[3], (100., 50.)));
}

#[test]
fn dragging_a_handle_edits_the_path_and_writes_it() {
    let mut doc = load(FILE);
    let view = doc.find_by_name("view").unwrap().id;
    let path = doc.view_path(view).unwrap().clone();
    let handles = path.handles();
    assert_eq!(handles.len(), 5);
    assert_eq!(handles[2], ((260., 75.), HandleKind::Control));
    let moved = path.with_handle(2, (300., 60.));
    assert_eq!(
        moved.segments[0],
        PathSegment::Quad {
            x: 120.,
            y: 25.,
            control_x: 300.,
            control_y: 60.
        }
    );
    let undo = doc
        .apply(Op::SetViewPath {
            id: view,
            path: Some(moved),
        })
        .unwrap();
    assert!(
        doc.to_qml().contains("        path: Path {\n            startX: 120\n            startY: 100\n            PathQuad { x: 120; y: 25; controlX: 300; controlY: 60 }\n"),
        "{}",
        doc.to_qml()
    );
    doc.apply(undo).unwrap();
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn a_repeater_in_a_row_takes_the_room_of_its_delegates() {
    use scene::Evaluator;
    let doc = load(
        "import QtQuick\n\nItem {\n    Row {\n        spacing: 10\n        Rectangle { id: first; width: 40; height: 40 }\n        Repeater {\n            id: rep\n            model: 3\n            delegate: Rectangle { width: 40 + index * 10; height: 30 }\n        }\n        Rectangle { id: last; width: 40; height: 40 }\n    }\n}\n",
    );
    let eval = Evaluator::new(&doc, None);
    let rep = doc.find_by_name("rep").unwrap().id;
    let cells: Vec<(f64, f64)> = eval
        .repeater_cells(rep)
        .iter()
        .map(|c| (c.origin.x, c.size.x))
        .collect();
    assert_eq!(cells, [(0., 40.), (50., 50.), (110., 60.)]);
    // The next item comes after the delegates: 40 + 10 + (40 + 10 + 50 + 10 + 60) + 10.
    let last = doc.find_by_name("last").unwrap().id;
    assert_eq!(eval.geometry(last).origin.x, 230.);
}
