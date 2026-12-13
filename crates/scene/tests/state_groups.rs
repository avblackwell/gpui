//! State groups: a `StateGroup` holds its own states and transitions, which load into
//! the model in that group, save back in place, and may reuse names from other groups.

use scene::{Op, PropValue, SceneDocument, State, Transition, STATE_GROUP};

const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    states: [
        State {
            name: "on"
            PropertyChanges {
                target: lamp
                color: "#ffcc00"
            }
        }
    ]

    Rectangle {
        id: lamp
        width: 40
        height: 40
    }

    StateGroup {
        id: sizes
        states: [
            State {
                name: "on"
                PropertyChanges {
                    target: lamp
                    width: 80
                }
            },
            State {
                name: "big"
                extend: "on"
                PropertyChanges {
                    target: lamp
                    height: 80
                }
            }
        ]
        transitions: [
            Transition {
                id: grow
                to: "big"
                NumberAnimation {
                    target: lamp
                    property: "height"
                    duration: 200
                }
            }
        ]
    }
}
"##;

#[test]
fn groups_load_and_save_in_place() {
    let loaded = SceneDocument::from_qml(FILE).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let doc = loaded.document;
    let group = doc.find_by_name("sizes").unwrap().id;
    assert_eq!(doc.item(group).unwrap().type_name, STATE_GROUP);
    assert_eq!(doc.state_groups(), vec![group]);
    let root_states: Vec<&str> = doc.states_in(None).map(|s| s.name.as_str()).collect();
    let group_states: Vec<&str> = doc
        .states_in(Some(group))
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(root_states, ["on"]);
    assert_eq!(group_states, ["on", "big"]);
    // Names repeat across groups; ids do not.
    let root_on = doc.find_state("on").unwrap().id;
    let group_on = doc.find_state_in(Some(group), "on").unwrap().id;
    assert_ne!(root_on, group_on);
    let big = doc.find_state_in(Some(group), "big").unwrap();
    assert_eq!(big.extend, Some(group_on));
    assert_eq!(doc.transitions_in(Some(group)).count(), 1);
    assert_eq!(doc.transitions_in(None).count(), 0);
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn group_edits_stay_in_their_group() {
    let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
    let group = doc.find_by_name("sizes").unwrap().id;
    let lamp = doc.find_by_name("lamp").unwrap().id;
    let mut state = State::in_group("tall", Some(group));
    state
        .overrides
        .insert((lamp, "height".into()), PropValue::Number(120.));
    let index = doc.states().len();
    doc.apply(Op::AddState { state, index }).unwrap();
    // A name already used in this group is refused; in another group it is fine.
    let dup = State::in_group("big", Some(group));
    assert!(doc
        .apply(Op::AddState {
            state: dup,
            index: doc.states().len()
        })
        .is_err());
    let root_big = State::new("big");
    doc.apply(Op::AddState {
        state: root_big,
        index: doc.states().len(),
    })
    .unwrap();
    let mut transition = Transition::new(None);
    transition.group = Some(group);
    doc.apply(Op::AddTransition {
        transition,
        index: doc.transitions().len(),
    })
    .unwrap();

    let text = doc.to_qml();
    let group_start = text.find("StateGroup {").unwrap();
    let tall = text.find("name: \"tall\"").unwrap();
    assert!(tall > group_start, "{text}");
    // The root's new state is written with the root's states, before the group.
    let root_big = text.find("name: \"big\"").unwrap();
    assert!(root_big < group_start, "{text}");
    let reread = SceneDocument::from_qml(&text).unwrap();
    assert!(reread.warnings.is_empty(), "{:?}", reread.warnings);
    assert_eq!(reread.document.states_in(Some(group)).count(), 3);
    assert_eq!(reread.document.transitions_in(Some(group)).count(), 2);

    // The group cannot go while it has states.
    assert!(doc.apply(Op::RemoveItem { id: group }).is_err());
}
