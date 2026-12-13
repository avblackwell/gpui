//! States (extend, when, default state) and transitions: the model rules and how they
//! read from and write to QML.

use scene::{
    Animation, AnimationKind, Easing, Expr, Op, OpError, PropValue, SceneDocument, State,
    StateMatch, Transition,
};

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

fn num(n: f64) -> PropValue {
    PropValue::Number(n)
}

/// A file in the editor's own style, as Qt Design Studio writes states and transitions.
const DESIGN_STUDIO: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    state: "open"

    Rectangle {
        id: panel
        x: 0
        width: 100
        height: 100
        color: "#41cd52"
    }

    Text {
        id: label
        text: "Hi"
    }
    states: [
        State {
            name: "open"
            when: toggle.checked
            PropertyChanges {
                target: panel
                x: 200
            }
        },
        State {
            name: "openDim"
            extend: "open"
            PropertyChanges {
                target: panel
                opacity: 0.5
            }
        }
    ]
    transitions: [
        Transition {
            id: transition
            from: "*"
            to: "open,openDim"
            ParallelAnimation {
                SequentialAnimation {
                    PauseAnimation {
                        duration: 50
                    }

                    PropertyAnimation {
                        target: panel
                        property: "x"
                        duration: 150
                        easing.type: Easing.InOutQuad
                    }
                }

                SequentialAnimation {
                    PauseAnimation {
                        duration: 0
                    }

                    PropertyAnimation {
                        target: panel
                        property: "opacity"
                        duration: 200
                        easing.bezierCurve: [0.25, 0.1, 0.25, 1, 1, 1]
                    }
                }
            }
        }
    ]
}
"##;

#[test]
fn design_studio_file_reads_and_saves_unchanged() {
    let doc = load(DESIGN_STUDIO);
    assert_eq!(doc.to_qml(), DESIGN_STUDIO);

    let open = doc.find_state("open").unwrap();
    let dim = doc.find_state("openDim").unwrap();
    assert_eq!(open.when, Some(Expr::new("toggle.checked")));
    assert_eq!(dim.extend, Some(open.id));
    assert_eq!(doc.default_state(), Some(open.id));

    let [transition] = doc.transitions() else {
        panic!("one transition")
    };
    assert_eq!(transition.name.as_deref(), Some("transition"));
    assert_eq!(transition.from, StateMatch::Any);
    assert_eq!(
        transition.to,
        StateMatch::States(vec![Some(open.id), Some(dim.id)])
    );
    let panel = doc.find_by_name("panel").unwrap().id;
    assert_eq!(
        transition.animations,
        vec![
            Animation {
                kind: AnimationKind::Property,
                target: Some(panel),
                property: "x".into(),
                delay: 50,
                duration: 150,
                easing: Easing::Type("InOutQuad".into()),
            },
            Animation {
                kind: AnimationKind::Property,
                target: Some(panel),
                property: "opacity".into(),
                delay: 0,
                duration: 200,
                easing: Easing::Bezier(vec![0.25, 0.1, 0.25, 1., 1., 1.]),
            },
        ]
    );
    assert_eq!(transition.duration(), 200);
}

#[test]
fn extended_states_inherit_overrides() {
    let doc = load(DESIGN_STUDIO);
    let panel = doc.find_by_name("panel").unwrap().id;
    let open = doc.find_state("open").unwrap().id;
    let dim = doc.find_state("openDim").unwrap().id;

    assert_eq!(doc.resolve(panel, "x", Some(dim)), Some(num(200.)));
    assert_eq!(doc.resolve(panel, "opacity", Some(dim)), Some(num(0.5)));
    assert_eq!(doc.resolve(panel, "opacity", Some(open)), Some(num(1.)));
    assert_eq!(doc.inherited_from(panel, "x", Some(dim)), Some(open));
    assert_eq!(doc.inherited_from(panel, "opacity", Some(dim)), None);
    assert!(!doc.is_set(panel, "x", Some(dim)));
}

#[test]
fn extend_cycles_and_in_use_states_are_refused() {
    let mut doc = load(DESIGN_STUDIO);
    let open = doc.find_state("open").unwrap().clone();
    let dim = doc.find_state("openDim").unwrap().id;

    let cycle = Op::EditState {
        id: open.id,
        name: open.name.clone(),
        when: None,
        extend: Some(dim),
    };
    assert_eq!(doc.apply(cycle), Err(OpError::ExtendCycle));
    let own = Op::EditState {
        id: open.id,
        name: open.name.clone(),
        when: None,
        extend: Some(open.id),
    };
    assert_eq!(doc.apply(own), Err(OpError::ExtendCycle));

    // "open" is the default, is extended and is named by a transition.
    assert!(matches!(
        doc.apply(Op::RemoveState { id: open.id }),
        Err(OpError::StateInUse(_))
    ));

    // Names must be unique and usable in a `from` or `to` list.
    for name in ["openDim", "a,b", "*", " "] {
        let edit = Op::EditState {
            id: open.id,
            name: name.into(),
            when: None,
            extend: None,
        };
        assert!(doc.apply(edit).is_err(), "{name:?}");
    }
}

#[test]
fn renaming_a_state_rewrites_what_names_it() {
    let mut doc = load(DESIGN_STUDIO);
    let open = doc.find_state("open").unwrap().clone();
    doc.apply(Op::EditState {
        id: open.id,
        name: "shown".into(),
        when: open.when.clone(),
        extend: None,
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(text.contains("state: \"shown\""), "{text}");
    assert!(text.contains("extend: \"shown\""), "{text}");
    assert!(text.contains("to: \"shown,openDim\""), "{text}");
    assert!(!text.contains("\"open\""), "{text}");

    let again = load(&text);
    assert_eq!(again.to_qml(), text);
}

#[test]
fn default_state_round_trips_and_clears() {
    let mut doc = load(DESIGN_STUDIO);
    doc.apply(Op::SetDefaultState { state: None }).unwrap();
    let text = doc.to_qml();
    assert!(!text.contains("state:"), "{text}");
    assert_eq!(load(&text).default_state(), None);

    let dim = doc.find_state("openDim").unwrap().id;
    doc.apply(Op::SetDefaultState { state: Some(dim) }).unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains("    height: 300\n    state: \"openDim\"\n"),
        "{text}"
    );
    assert_eq!(load(&text).default_state(), Some(dim));
}

#[test]
fn a_default_state_binding_is_kept_and_locked() {
    let text = "import QtQuick\n\nItem {\n    state: busy ? \"wait\" : \"\"\n}\n";
    let doc = load(text);
    assert_eq!(doc.default_state(), None);
    assert!(!doc.default_state_editable());
    assert_eq!(doc.to_qml(), text);
}

#[test]
fn edited_transitions_are_written_in_design_studio_form() {
    let mut doc = load(
        r##"import QtQuick

Item {
    Rectangle {
        id: box
    }
    states: State {
        name: "big"
        PropertyChanges { target: box; width: 300 }
    }
    transitions: Transition {
        to: "big"
        reversible: true
        SequentialAnimation {
            PauseAnimation { duration: 100 }
            NumberAnimation { target: box; properties: "width,height"; duration: 300 }
        }
    }
}
"##,
    );
    let box_id = doc.find_by_name("box").unwrap().id;
    let mut transition = doc.transitions()[0].clone();
    assert!(transition.reversible);
    assert_eq!(transition.from, StateMatch::Any);
    assert_eq!(transition.animations.len(), 2);
    assert!(transition
        .animations
        .iter()
        .all(|a| a.delay == 100 && a.duration == 300 && a.kind == AnimationKind::Number));

    transition.animations.truncate(1);
    transition.animations[0].delay = 0;
    doc.apply(Op::SetTransition { transition }).unwrap();
    let text = doc.to_qml();
    let expected = r##"    transitions: Transition {
        from: "*"
        to: "big"
        reversible: true
        ParallelAnimation {
            SequentialAnimation {
                PauseAnimation {
                    duration: 0
                }

                NumberAnimation {
                    target: box
                    property: "width"
                    duration: 300
                }
            }
        }
    }
"##;
    assert!(text.contains(expected), "{text}");
    let again = load(&text);
    assert_eq!(again.to_qml(), text);
    assert_eq!(again.transitions()[0].animations[0].target, Some(box_id));
}

#[test]
fn new_transitions_and_states_are_added_to_the_file() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    let root = doc.root();
    let mut big = State::new("big");
    big.overrides.insert((root, "width".into()), num(500.));
    let big_id = big.id;
    doc.apply(Op::AddState {
        state: big,
        index: 0,
    })
    .unwrap();
    let mut transition = Transition::new(Some(doc.unique_name("transition")));
    transition.to = StateMatch::States(vec![Some(big_id)]);
    for (id, prop) in doc.changed_properties(&[]) {
        transition.animations.push(Animation::new(id, prop));
    }
    doc.apply(Op::AddTransition {
        transition,
        index: 0,
    })
    .unwrap();
    doc.apply(Op::SetDefaultState {
        state: Some(big_id),
    })
    .unwrap();

    let text = doc.to_qml();
    let again = load(&text);
    assert_eq!(again.to_qml(), text);
    assert_eq!(again.transitions().len(), 1);
    assert_eq!(again.transitions()[0].name.as_deref(), Some("transition1"));
    assert_eq!(again.transitions()[0].animations[0].property, "width");
    assert!(again.default_state().is_some());

    // A transition id shares the namespace of item ids.
    let rename = Op::RenameItem {
        id: root,
        name: "transition1".into(),
    };
    assert!(matches!(doc.apply(rename), Err(OpError::DuplicateName(_))));
}

#[test]
fn transitions_the_editor_cannot_model_are_kept_as_text() {
    let text = r##"import QtQuick

Item {
    transitions: [
        Transition {
            ScriptAction { script: console.log("hi") }
        }
    ]
}
"##;
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert_eq!(loaded.warnings.len(), 1);
    assert!(loaded.document.transitions().is_empty());
    assert_eq!(loaded.document.to_qml(), text);
}

#[test]
fn animations_of_deleted_items_come_back_on_undo() {
    let mut doc = load(DESIGN_STUDIO);
    let panel = doc.find_by_name("panel").unwrap().id;
    let before = doc.clone();
    let inverse = doc.apply(Op::RemoveItem { id: panel }).unwrap();
    let text = doc.to_qml();
    assert!(!text.contains("target: panel"), "{text}");
    doc.apply(inverse).unwrap();
    assert_eq!(doc, before);
    assert_eq!(doc.to_qml(), DESIGN_STUDIO);
}

/// Qt Design Studio's project template: blank lines between a state's members, and
/// `PropertyChanges` in another order than the editor's. Saving without touching the
/// states keeps them as they were; editing one writes that one in the editor's style.
const TEMPLATE_STATES: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Text {
        id: label
        text: qsTr("Hello")
    }

    Rectangle {
        id: panel
        color: "red"
    }
    states: [
        State {
            name: "clicked"

            PropertyChanges {
                target: panel
                color: "blue"
            }

            PropertyChanges {
                target: label
                text: qsTr("Button Checked")
            }
        },
        State {
            name: "other"
            PropertyChanges {
                target: label
                text: qsTr("Other")
            }
        }
    ]
}
"##;

#[test]
fn unchanged_states_save_as_they_were_read() {
    let mut doc = load(TEMPLATE_STATES);
    assert_eq!(doc.to_qml(), TEMPLATE_STATES);

    // An edit elsewhere leaves them alone.
    let panel = doc.find_by_name("panel").unwrap().id;
    doc.apply(Op::SetProp {
        id: panel,
        state: None,
        prop: "width".into(),
        value: Some(num(50.)),
    })
    .unwrap();
    assert!(doc
        .to_qml()
        .contains("name: \"clicked\"\n\n            PropertyChanges"));

    // Editing a state writes it again; the other keeps its text.
    let clicked = doc.find_state("clicked").unwrap().id;
    doc.apply(Op::SetProp {
        id: panel,
        state: Some(clicked),
        prop: "color".into(),
        value: Some(PropValue::Color(scene::Rgba::rgb(0x00ff00))),
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(!text.contains("name: \"clicked\"\n\n"));
    assert!(text.contains("color: \"#00ff00\""));
    assert!(text.contains("        State {\n            name: \"other\"\n            PropertyChanges {\n                target: label\n                text: qsTr(\"Other\")\n            }\n        }\n"));

    // Renaming a target writes the states that name it again.
    let mut doc = load(TEMPLATE_STATES);
    let label = doc.find_by_name("label").unwrap().id;
    doc.apply(Op::RenameItem {
        id: label,
        name: "title".into(),
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(!text.contains("target: label"));
    assert!(text.contains("target: title"));
}

/// `states: State { ... }`, one state without a list, saves as it was until it is edited.
#[test]
fn a_single_state_saves_without_a_list() {
    let text = "import QtQuick\n\nRectangle {\n    id: root\n    color: \"white\"\n\n    states: State {\n        name: \"dim\"\n        PropertyChanges {\n            root.color: \"gray\"\n        }\n    }\n}\n";
    let mut doc = load(text);
    assert_eq!(doc.to_qml(), text);
    let dim = doc.find_state("dim").unwrap().id;
    let root = doc.root();
    doc.apply(Op::SetProp {
        id: root,
        state: Some(dim),
        prop: "color".into(),
        value: Some(PropValue::Color(scene::Rgba::rgb(0x000000))),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert!(saved.contains("states: [\n        State {"), "{saved}");
    assert!(saved.contains("color: \"#000000\""), "{saved}");
}
