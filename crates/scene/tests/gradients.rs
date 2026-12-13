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
