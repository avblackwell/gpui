//! Rectangle gradients: reading, writing in place and editing `gradient: Gradient { ... }`.

use scene::eval::{Gradient, GradientStop};
use scene::{Evaluator, Expr, Op, Rgba, SceneDocument};

const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 100

    Rectangle {
        id: card
        width: 80
        height: 40
        gradient: Gradient {
            GradientStop { position: 0.0; color: "red" }
            GradientStop {
                position: 1.0
                color: "#0000ff"
            }
        }
    }
}
"##;

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

fn stop(position: &str, color: &str) -> GradientStop {
    GradientStop {
        position: Expr::new(position),
        color: Expr::new(color),
    }
}

#[test]
fn unchanged_gradients_are_kept_as_written() {
    let doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    assert_eq!(doc.file_gradient(card).unwrap().stops.len(), 2);
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn edited_gradients_are_rewritten_read_back_and_undone() {
    let mut doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    let gradient = Gradient {
        horizontal: true,
        kind: Default::default(),
        stops: vec![
            stop("0", "\"#ff0000\""),
            stop("0.5", "\"#00ff00\""),
            stop("1", "\"#0000ff\""),
        ],
    };
    let inverse = doc
        .apply(Op::SetGradient {
            id: card,
            gradient: Some(gradient.clone()),
        })
        .unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains(
            "        height: 40\n        gradient: Gradient {\n            orientation: Gradient.Horizontal\n            GradientStop { position: 0; color: \"#ff0000\" }\n            GradientStop { position: 0.5; color: \"#00ff00\" }\n            GradientStop { position: 1; color: \"#0000ff\" }\n        }\n    }\n"
        ),
        "{text}"
    );
    let again = load(&text);
    assert_eq!(again.file_gradient(card), Some(&gradient));
    let eval = Evaluator::new(&again, None);
    let (horizontal, stops) = eval.gradient(card).unwrap();
    assert!(horizontal);
    assert_eq!(stops[1], (0.5, Rgba::from_hex("#00ff00").unwrap()));
    doc.apply(inverse).unwrap();
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn gradients_can_be_added_and_removed() {
    let start = "import QtQuick\nItem {\n    Rectangle {\n        id: a\n        width: 10\n        Item {}\n    }\n}\n";
    let mut doc = load(start);
    let a = doc.find_by_name("a").unwrap().id;
    let inverse = doc
        .apply(Op::SetGradient {
            id: a,
            gradient: Some(Gradient {
                horizontal: false,
                kind: Default::default(),
                stops: vec![stop("0", "\"white\""), stop("1", "\"black\"")],
            }),
        })
        .unwrap();
    assert!(doc.to_qml().contains(
        "        width: 10\n        gradient: Gradient {\n            GradientStop { position: 0; color: \"white\" }\n            GradientStop { position: 1; color: \"black\" }\n        }\n        Item {}\n"
    ), "{}", doc.to_qml());
    doc.apply(inverse).unwrap();
    assert_eq!(doc.to_qml(), start);
}

#[test]
fn bad_gradients_are_refused() {
    let mut doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    let root = doc.root();
    let empty = Gradient {
        horizontal: false,
        kind: Default::default(),
        stops: Vec::new(),
    };
    assert!(doc
        .apply(Op::SetGradient {
            id: card,
            gradient: Some(empty),
        })
        .is_err());
    let broken = Gradient {
        horizontal: false,
        kind: Default::default(),
        stops: vec![stop("0", "(")],
    };
    assert!(doc
        .apply(Op::SetGradient {
            id: card,
            gradient: Some(broken),
        })
        .is_err());
    let text = load("import QtQuick\nItem {\n    Text { id: t }\n}\n");
    let t = text.find_by_name("t").unwrap().id;
    let mut text = text;
    assert!(text
        .apply(Op::SetGradient {
            id: t,
            gradient: None,
        })
        .is_err());
    assert!(doc
        .apply(Op::SetGradient {
            id: root,
            gradient: None
        })
        .is_ok());
    assert_eq!(doc.to_qml(), FILE);
}

const SHAPES: &str = r##"import QtQuick
import QtQuick.Shapes
import QtQuick.Studio.Components

Item {
    id: root
    width: 400
    height: 300

    RectangleItem {
        id: radial
        width: 100
        height: 80
        gradient: RadialGradient {
            centerX: 50
            centerY: 40
            centerRadius: 40
            focalX: 50
            focalY: 40
            GradientStop { position: 0; color: "white" }
            GradientStop { position: 1; color: "#000000" }
        }
    }

    EllipseItem {
        id: conical
        width: 100
        height: 100
        gradient: ConicalGradient {
            centerX: 50
            centerY: 50
            angle: 90
            GradientStop { position: 0; color: "red" }
            GradientStop { position: 1; color: "blue" }
        }
    }

    TriangleItem {
        id: linear
        width: 100
        height: 100
        gradient: LinearGradient {
            x1: 0
            y1: 0
            x2: width
            y2: 0
            GradientStop { position: 0; color: "red" }
            GradientStop { position: 1; color: "blue" }
        }
    }
}
"##;

#[test]
fn shape_gradients_are_read_evaluated_and_written() {
    use scene::eval::{GradientGeometry, GradientKind};
    let mut doc = load(SHAPES);
    assert_eq!(doc.to_qml(), SHAPES, "kept as written");
    let id = |name: &str| doc.find_by_name(name).unwrap().id;
    let (radial, conical, linear) = (id("radial"), id("conical"), id("linear"));
    {
        let eval = Evaluator::new(&doc, None);
        let (geometry, stops) = eval.gradient_geometry(radial).unwrap();
        assert_eq!(
            geometry,
            GradientGeometry::Radial {
                center: (50., 40.),
                radius: 40.
            }
        );
        assert_eq!(stops.len(), 2);
        assert_eq!(
            eval.gradient_geometry(conical).unwrap().0,
            GradientGeometry::Conical {
                center: (50., 50.),
                angle: 90.
            }
        );
        // Bindings are evaluated in the item's scope.
        assert_eq!(
            eval.gradient_geometry(linear).unwrap().0,
            GradientGeometry::Linear {
                from: (0., 0.),
                to: (100., 0.)
            }
        );
    }

    // An edited gradient is written as its own kind.
    let mut gradient = doc.file_gradient(conical).unwrap().clone();
    gradient.kind = GradientKind::Conical {
        center_x: Expr::new("50"),
        center_y: Expr::new("50"),
        angle: Expr::new("45"),
    };
    doc.apply(Op::SetGradient {
        id: conical,
        gradient: Some(gradient),
    })
    .unwrap();
    let qml = doc.to_qml();
    assert!(
        qml.contains("gradient: ConicalGradient {\n            centerX: 50\n            centerY: 50\n            angle: 45\n            GradientStop { position: 0; color: \"red\" }"),
        "{qml}"
    );
    let reread = load(&qml);
    assert_eq!(
        reread.file_gradient(conical).unwrap().kind,
        doc.file_gradient(conical).unwrap().kind
    );
}
