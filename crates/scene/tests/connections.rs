//! Custom properties and signal connections: reading, editing, writing and undo.

use scene::{
    Action, ConnectionTarget, CustomProperty, Evaluator, Expr, Handler, Op, SceneDocument,
    Statement,
};

const FILE: &str = r##"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 300
    property bool busy: false
    readonly property real ratio: width / height // derived

    Button {
        id: button
        text: "Go"

        Connections {
            id: connections
            target: button
            function onClicked() { root.state = "busy" }
        }
    }

    Rectangle {
        id: box
        width: root.busy ? 200 : 100
        height: 50

        Connections {
            target: button
            onPressed: {
                box.opacity = 0.5
                console.log("pressed")
            }
        }
    }

    Connections {
        // A comment keeps this one as text.
        target: root
        onWidthChanged: console.log(width)
    }
}
"##;

fn load() -> SceneDocument {
    SceneDocument::from_qml(FILE).expect("valid").document
}

#[test]
fn reads_and_saves_unchanged() {
    let doc = load();
    assert_eq!(doc.to_qml(), FILE);
    let root = doc.root();
    let custom = &doc.item(root).unwrap().custom;
    assert_eq!(custom.len(), 2);
    assert_eq!(
        custom[0],
        CustomProperty::new("busy", "bool", Some("false"))
    );
    assert_eq!(custom[1].modifiers, "readonly ");
    assert_eq!(custom[1].value.as_ref().unwrap().source, "width / height");

    let connections = doc.connections();
    assert_eq!(connections.len(), 2, "the commented one stays text");
    let button = doc.find_by_name("button").unwrap().id;
    let (owner, first) = &connections[0];
    assert_eq!(*owner, button);
    assert_eq!(first.name.as_deref(), Some("connections"));
    assert_eq!(first.target, ConnectionTarget::Item(button));
    assert_eq!(
        first.handlers,
        vec![Handler::new("clicked", "root.state = \"busy\"")]
    );
    let (_, second) = &connections[1];
    assert_eq!(second.handlers[0].signal, "pressed");
    assert_eq!(
        second.handlers[0].body,
        "box.opacity = 0.5\nconsole.log(\"pressed\")"
    );
    assert_eq!(
        Statement::parse(&first.handlers[0].body).map(|s| s.action),
        Some(Action::ChangeState {
            target: "root".into(),
            state: "busy".into()
        })
    );
    // Connection names are taken.
    assert!(doc.name_in_use("connections"));
}

#[test]
fn custom_properties_feed_bindings_and_save() {
    let mut doc = load();
    let root = doc.root();
    let box_id = doc.find_by_name("box").unwrap().id;
    assert_eq!(
        Evaluator::new(&doc, None).number(box_id, "width"),
        Some(100.)
    );

    let mut custom = doc.item(root).unwrap().custom.clone();
    custom[0].value = Some(Expr::new("true".to_string()));
    custom.push(CustomProperty::new("speed", "real", Some("1.5")));
    doc.apply(Op::SetCustomProperties {
        id: root,
        properties: custom,
    })
    .unwrap();
    assert_eq!(
        Evaluator::new(&doc, None).number(box_id, "width"),
        Some(200.)
    );

    let text = doc.to_qml();
    assert!(text.contains(
        "    property bool busy: true\n    readonly property real ratio: width / height // derived\n    property real speed: 1.5\n"
    ));
    let again = SceneDocument::from_qml(&text).unwrap().document;
    assert_eq!(again.to_qml(), text);

    // Names must be identifiers, unique, and not a property of the type.
    for bad in ["Speed", "width", "busy"] {
        let mut custom = doc.item(root).unwrap().custom.clone();
        custom.push(CustomProperty::new(bad, "int", None));
        assert!(doc
            .apply(Op::SetCustomProperties {
                id: root,
                properties: custom
            })
            .is_err());
    }
}

#[test]
fn edited_and_new_connections_are_written() {
    let mut doc = load();
    let button = doc.find_by_name("button").unwrap().id;
    let root = doc.root();

    let mut connections = doc.item(button).unwrap().connections.clone();
    connections[0].handlers[0].body = "root.state = \"\"".into();
    doc.apply(Op::SetConnections {
        id: button,
        connections,
    })
    .unwrap();

    let mut new = doc.item(root).unwrap().connections.clone();
    new.push(scene::Connection {
        id: scene::ConnectionId::new(),
        name: None,
        target: ConnectionTarget::Item(button),
        handlers: vec![Handler::new(
            "released",
            Statement {
                condition: vec![scene::Comparison {
                    and: true,
                    left: "root.width".into(),
                    compare: scene::Compare::Greater,
                    right: "300".into(),
                }],
                action: Action::PrintMessage {
                    message: "wide".into(),
                },
                otherwise: None,
            }
            .to_js(),
        )],
    });
    doc.apply(Op::SetConnections {
        id: root,
        connections: new,
    })
    .unwrap();

    let text = doc.to_qml();
    assert!(text.contains(
        "        Connections {\n            id: connections\n            target: button\n            function onClicked() { root.state = \"\" }\n        }\n"
    ));
    assert!(text.contains(
        "    Connections {\n        target: button\n        function onReleased() {\n            if (root.width > 300) {\n                console.log(\"wide\")\n            }\n        }\n    }\n}\n"
    ));
    // The box's connection is untouched, so it keeps its old form.
    assert!(text.contains("            onPressed: {\n"));
    let again = SceneDocument::from_qml(&text).unwrap().document;
    assert_eq!(again.to_qml(), text);
    assert_eq!(again.connections().len(), 3);
}

#[test]
fn renamed_targets_and_undo() {
    let mut doc = load();
    let button = doc.find_by_name("button").unwrap().id;
    doc.apply(Op::RenameItem {
        id: button,
        name: "go".into(),
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(text.contains("target: go\n"));
    assert!(!text.contains("target: button"));

    // Deleting the box takes its connection; undo brings it back.
    let mut doc = load();
    let box_id = doc.find_by_name("box").unwrap().id;
    let applied = doc
        .apply_all([Op::RemoveItem { id: box_id }])
        .expect("removes");
    assert_eq!(doc.connections().len(), 1);
    applied.revert(&mut doc);
    assert_eq!(doc.connections().len(), 2);
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn hand_written_code_is_checked_for_unclosed_brackets_and_strings() {
    use scene::check_js;
    assert_eq!(
        check_js("if (a) {\n    b(\"}\") // )\n} else { c[0] = `x${d}` }"),
        None
    );
    let p = check_js("if (a) {\n    b(1\n}").unwrap();
    assert_eq!((p.line, p.column), (2, 0));
    assert!(
        p.message
            .contains("does not match the ( on line 2, column 6"),
        "{}",
        p.message
    );
    let p = check_js("console.log(\"hi)").unwrap();
    assert_eq!((p.line, p.column), (0, 12));
    assert!(p.message.contains("string is not closed"));
    let p = check_js("x = 1;\n{").unwrap();
    assert_eq!(
        (p.line, p.column, p.message.as_str()),
        (1, 0, "This { is not closed with }.")
    );
    assert!(check_js("a)").unwrap().message.contains("nothing to close"));
    assert!(check_js("/* open").is_some());
}
