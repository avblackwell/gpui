//! Edits made in the States and Transitions views. Each one is a single undoable
//! transaction, and removing a state also clears what refers to it, so the removal can
//! never leave a dangling `extend`, default state or transition endpoint.

use gpui::{App, Entity};
use scene::{
    Animation, Expr, Op, OpError, PropValue, SceneDocument, State, StateId, StateMatch, Transition,
    TransitionId,
};

use crate::document::Document;

/// Adds a state after the others, with no changes yet, and starts editing in it.
pub fn add_state(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let state = State::in_group(doc.scene().unique_state_name("state1"), doc.state_group());
        let id = state.id;
        let index = doc.scene().states().len();
        let added = doc.transact(format!("Add state {}", state.name), None, cx, |tx| {
            tx.apply(Op::AddState { state, index })
        });
        if added.is_ok() {
            doc.set_active_state(Some(id), cx);
        }
    });
}

/// Adds a copy of `id` with all its changes right after it, and starts editing in it.
pub fn clone_state(document: &Entity<Document>, id: StateId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let (Some(source), Some(index)) = (scene.state(id), scene.state_index(id)) else {
            return;
        };
        let mut state = source.clone();
        state.id = StateId::new();
        state.name = scene.unique_state_name(&format!("{}1", source.name));
        let new_id = state.id;
        let label = format!("Clone state {}", source.name);
        let added = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::AddState {
                state,
                index: index + 1,
            })
        });
        if added.is_ok() {
            doc.set_active_state(Some(new_id), cx);
        }
    });
}

/// Removes a state. States extending it extend what it extended instead, transitions stop
/// naming it, and if it was the default the scene starts in base.
pub fn remove_state(document: &Entity<Document>, id: StateId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let Some(state) = doc.scene().state(id).cloned() else {
            return;
        };
        let _ = doc.transact(format!("Delete state {}", state.name), None, cx, |tx| {
            if tx.doc().default_state() == Some(id) {
                tx.apply(Op::SetDefaultState { state: None })?;
            }
            // A group that starts in this state starts in base instead.
            if let Some(group) = state.group {
                let current = tx.doc().item(group).and_then(|g| g.props.get("state"));
                if current == Some(&PropValue::String(state.name.clone())) {
                    tx.apply(Op::SetProp {
                        id: group,
                        state: None,
                        prop: "state".into(),
                        value: None,
                    })?;
                }
            }
            let children: Vec<State> = tx.doc().extended_by(id).cloned().collect();
            for child in children {
                tx.apply(Op::EditState {
                    id: child.id,
                    name: child.name,
                    when: child.when,
                    extend: state.extend,
                })?;
            }
            let transitions: Vec<Transition> = tx
                .doc()
                .transitions()
                .iter()
                .filter(|t| t.refers_to_state(id))
                .cloned()
                .collect();
            for mut transition in transitions {
                transition.from = transition.from.without(id);
                transition.to = transition.to.without(id);
                tx.apply(Op::SetTransition { transition })?;
            }
            tx.apply(Op::RemoveState { id })
        });
    });
}

/// Changes a state's name, `when` condition or the state it extends. Reports invalid
/// names and cycles in the status bar and changes nothing.
pub fn edit_state(
    document: &Entity<Document>,
    id: StateId,
    edit: impl FnOnce(&mut State),
    cx: &mut App,
) -> Result<(), OpError> {
    document.update(cx, |doc, cx| {
        let Some(mut state) = doc.scene().state(id).cloned() else {
            return Ok(());
        };
        let before = state.clone();
        edit(&mut state);
        if state.name == before.name && state.when == before.when && state.extend == before.extend {
            return Ok(());
        }
        let label = if state.name != before.name {
            format!("Rename state to {}", state.name)
        } else if state.when != before.when {
            format!("Set when of {}", state.name)
        } else {
            format!("Set extend of {}", state.name)
        };
        doc.transact(label, None, cx, |tx| {
            tx.apply(Op::EditState {
                id,
                name: state.name,
                when: state.when,
                extend: state.extend,
            })
        })
    })
}

/// `text` as a `when` condition: empty clears it.
pub fn when_from_text(text: &str) -> Option<Expr> {
    let text = text.trim();
    (!text.is_empty()).then(|| Expr::new(text))
}

/// Adds an empty state group to the root and shows it.
pub fn add_state_group(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let root = scene.root();
        let index = scene.item(root).map_or(0, |r| r.children.len());
        let group = scene::Item::new(scene::STATE_GROUP, scene.unique_name("stateGroup"));
        let id = group.id;
        let added = doc.transact("Add state group", None, cx, |tx| {
            tx.apply(Op::InsertItem {
                subtree: scene::Subtree::single(group),
                parent: root,
                index,
            })
        });
        if added.is_ok() {
            doc.set_state_group(Some(id), cx);
        }
    });
}

/// The edits that empty a state group of its transitions and states, states extending
/// others last to go first.
pub fn clear_group_ops(scene: &SceneDocument, group: scene::ItemId) -> Vec<Op> {
    let mut ops: Vec<Op> = scene
        .transitions_in(Some(group))
        .map(|t| Op::RemoveTransition { id: t.id })
        .collect();
    let mut left: Vec<&State> = scene.states_in(Some(group)).collect();
    while !left.is_empty() {
        // States nothing left extends can go now.
        let (free, kept): (Vec<&State>, Vec<&State>) = left
            .iter()
            .partition(|s| !left.iter().any(|other| other.extend == Some(s.id)));
        if free.is_empty() {
            break;
        }
        ops.extend(free.iter().map(|s| Op::RemoveState { id: s.id }));
        left = kept;
    }
    ops
}

/// Removes a state group with its states and transitions, in one undo step.
pub fn remove_state_group(document: &Entity<Document>, group: scene::ItemId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let mut ops = clear_group_ops(doc.scene(), group);
        ops.push(Op::RemoveItem { id: group });
        let _ = doc.transact("Delete state group", None, cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        });
    });
}

/// Makes a state group start in `state`, or in base with `None`, by its `state` property.
pub fn set_group_default(
    document: &Entity<Document>,
    group: scene::ItemId,
    state: Option<StateId>,
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let name = state
            .and_then(|id| doc.scene().state(id))
            .map(|s| s.name.clone());
        let value = name.clone().map(PropValue::String);
        let label = format!("Set default state to {}", name.as_deref().unwrap_or("Base"));
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::SetProp {
                id: group,
                state: None,
                prop: "state".into(),
                value,
            })
        });
    });
}

/// Makes `state` (or base, with `None`) the state the scene starts in.
pub fn set_default_state(document: &Entity<Document>, state: Option<StateId>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        if doc.scene().default_state() == state {
            return;
        }
        if !doc.scene().default_state_editable() {
            doc.report_error(
                "The file sets the default state with a binding, which the editor keeps as \
                 text. Edit it in the code.",
                cx,
            );
            return;
        }
        let name = state
            .and_then(|id| doc.scene().state(id))
            .map_or("Base".to_string(), |s| s.name.clone());
        let _ = doc.transact(format!("Set default state to {name}"), None, cx, |tx| {
            tx.apply(Op::SetDefaultState { state })
        });
    });
}

/// Moves a state one place earlier (`-1`) or later (`1`). Order decides which `when`
/// wins when several are true.
pub fn move_state(document: &Entity<Document>, id: StateId, delta: isize, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let Some(state) = scene.state(id) else {
            return;
        };
        // Swap places with the neighbor in the same group.
        let group: Vec<StateId> = scene.states_in(state.group).map(|s| s.id).collect();
        let Some(position) = group.iter().position(|s| *s == id) else {
            return;
        };
        let Some(neighbor) = position
            .checked_add_signed(delta)
            .and_then(|ix| group.get(ix))
        else {
            return;
        };
        let Some(new_index) = scene.state_index(*neighbor) else {
            return;
        };
        let name = state.name.clone();
        let _ = doc.transact(format!("Move state {name}"), None, cx, |tx| {
            tx.apply(Op::MoveState {
                id,
                index: new_index,
            })
        });
    });
}

/// The states `id` may extend: any other state that does not already build on `id`.
pub fn extend_candidates(scene: &SceneDocument, id: StateId) -> Vec<(StateId, String)> {
    let group = scene.state(id).and_then(|s| s.group);
    scene
        .states_in(group)
        .filter(|state| !scene.state_chain(Some(state.id)).contains(&id))
        .map(|state| (state.id, state.name.clone()))
        .collect()
}

/// A bar for every property the transition's states change, so a new transition is
/// ready to tweak. With `Any` on both ends, every state counts.
pub fn changed_animations(scene: &SceneDocument, transition: &Transition) -> Vec<Animation> {
    let mut states: Vec<StateId> = transition
        .from
        .named_states()
        .chain(transition.to.named_states())
        .collect();
    let any =
        matches!(transition.from, StateMatch::Any) || matches!(transition.to, StateMatch::Any);
    if any {
        // Every state of the transition's group counts.
        states = scene.states_in(transition.group).map(|s| s.id).collect();
    }
    // States inherit the changes of the states they extend.
    let mut all = Vec::new();
    for state in &states {
        for id in scene.state_chain(Some(*state)) {
            if !all.contains(&id) {
                all.push(id);
            }
        }
    }
    scene
        .changed_properties(&all)
        .into_iter()
        .map(|(id, prop)| Animation::new(id, prop))
        .collect()
}

/// Adds a transition from any state to any state, with a bar for every property the
/// states change, and returns its id.
pub fn add_transition(document: &Entity<Document>, cx: &mut App) -> Option<TransitionId> {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let mut transition = Transition::new(Some(scene.unique_name("transition")));
        transition.group = doc.state_group();
        transition.animations = changed_animations(scene, &transition);
        let id = transition.id;
        let index = scene.transitions().len();
        doc.transact("Add transition", None, cx, |tx| {
            tx.apply(Op::AddTransition { transition, index })
        })
        .ok()
        .map(|()| id)
    })
}

pub fn remove_transition(document: &Entity<Document>, id: TransitionId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let _ = doc.transact("Delete transition", None, cx, |tx| {
            tx.apply(Op::RemoveTransition { id })
        });
    });
}

/// Applies `edit` to a copy of the transition and records it as one undo step.
pub fn edit_transition(
    document: &Entity<Document>,
    id: TransitionId,
    label: &str,
    edit: impl FnOnce(&mut Transition, &SceneDocument),
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let Some(mut transition) = doc.scene().transition(id).cloned() else {
            return;
        };
        edit(&mut transition, doc.scene());
        if doc.scene().transition(id) == Some(&transition) {
            return;
        }
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::SetTransition { transition })
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Selection;
    use gpui::{AppContext as _, TestAppContext};
    use scene::{sample, PropValue};

    fn setup(cx: &mut TestAppContext) -> Entity<Document> {
        let selection = cx.new(|_| Selection::default());
        cx.new(|_| Document::new(sample::screen01(), selection))
    }

    #[gpui::test]
    fn removing_a_state_clears_what_refers_to_it(cx: &mut TestAppContext) {
        let document = setup(cx);
        let pressed = document.read_with(cx, |doc, _| doc.scene().states()[0].id);
        cx.update(|cx| {
            clone_state(&document, pressed, cx);
            set_default_state(&document, Some(pressed), cx);
        });
        let clone = document.read_with(cx, |doc, _| {
            assert_eq!(doc.active_state(), Some(doc.scene().states()[1].id));
            doc.scene().states()[1].id
        });
        cx.update(|cx| {
            edit_state(&document, clone, |s| s.extend = Some(pressed), cx).unwrap();
            let t = add_transition(&document, cx).unwrap();
            edit_transition(
                &document,
                t,
                "Set to",
                |t, _| t.to = StateMatch::States(vec![Some(pressed)]),
                cx,
            );
        });
        let before = document.read_with(cx, |doc, _| doc.scene().clone());

        cx.update(|cx| remove_state(&document, pressed, cx));
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            assert!(scene.state(pressed).is_none());
            assert_eq!(scene.default_state(), None);
            assert_eq!(scene.state(clone).unwrap().extend, None);
            assert_eq!(scene.transitions()[0].to, StateMatch::Any);
            assert_eq!(doc.undo_label(), Some("Delete state pressed"));
        });

        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| assert_eq!(doc.scene(), &before));
    }

    #[gpui::test]
    fn new_transitions_animate_what_the_states_change(cx: &mut TestAppContext) {
        let document = setup(cx);
        let id = cx.update(|cx| add_transition(&document, cx)).unwrap();
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let transition = scene.transition(id).unwrap();
            let button = scene.find_by_name("submitButton").unwrap().id;
            assert_eq!(transition.name.as_deref(), Some("transition1"));
            assert_eq!(
                transition.animations,
                vec![Animation::new(button, "opacity")]
            );
        });
    }

    #[gpui::test]
    fn extended_states_show_inherited_values(cx: &mut TestAppContext) {
        let document = setup(cx);
        let pressed = document.read_with(cx, |doc, _| doc.scene().states()[0].id);
        cx.update(|cx| add_state(&document, cx));
        let added = document.read_with(cx, |doc, _| doc.active_state().unwrap());
        cx.update(|cx| edit_state(&document, added, |s| s.extend = Some(pressed), cx))
            .unwrap();
        document.read_with(cx, |doc, _| {
            let button = doc.scene().find_by_name("submitButton").unwrap().id;
            assert_eq!(doc.resolve(button, "opacity"), Some(PropValue::Number(0.7)));
            assert_eq!(doc.inherited_from(button, "opacity"), Some(pressed));
        });

        // A cycle is refused and reported.
        let cycle = cx.update(|cx| edit_state(&document, pressed, |s| s.extend = Some(added), cx));
        assert_eq!(cycle, Err(OpError::ExtendCycle));
        assert!(document.read_with(cx, |doc, _| doc.last_error().is_some()));
    }

    #[gpui::test]
    fn state_groups_keep_their_own_states(cx: &mut TestAppContext) {
        let document = setup(cx);
        let root_states = document.read_with(cx, |doc, _| doc.scene().states().len());
        cx.update(|cx| add_state_group(&document, cx));
        let group = document.read_with(cx, |doc, _| {
            let group = doc.state_group().expect("the new group is shown");
            assert_eq!(doc.scene().states_in(Some(group)).count(), 0);
            group
        });
        cx.update(|cx| {
            add_state(&document, cx);
            add_state(&document, cx);
            add_transition(&document, cx).unwrap();
        });
        let (first, second) = document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let states: Vec<StateId> = scene.states_in(Some(group)).map(|s| s.id).collect();
            assert_eq!(states.len(), 2);
            assert_eq!(scene.states_in(None).count(), root_states);
            assert_eq!(scene.transitions_in(Some(group)).count(), 1);
            assert_eq!(doc.active_state(), Some(states[1]));
            (states[0], states[1])
        });
        // Moving stays inside the group; the default is the group's `state` property.
        cx.update(|cx| {
            move_state(&document, second, -1, cx);
            set_group_default(&document, group, Some(first), cx);
        });
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let order: Vec<StateId> = scene.states_in(Some(group)).map(|s| s.id).collect();
            assert_eq!(order, vec![second, first]);
            let name = scene.state(first).unwrap().name.clone();
            assert_eq!(
                scene.item(group).unwrap().props.get("state"),
                Some(&PropValue::String(name))
            );
            assert!(scene.to_qml().contains("StateGroup {"));
        });
        // Showing the root's states leaves the group's state.
        document.update(cx, |doc, cx| doc.set_state_group(None, cx));
        document.read_with(cx, |doc, _| assert_eq!(doc.active_state(), None));

        cx.update(|cx| remove_state_group(&document, group, cx));
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            assert!(!scene.contains(group));
            assert!(scene.state(first).is_none());
            assert_eq!(scene.transitions().len(), 0);
        });
        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            assert!(doc.scene().contains(group));
            assert_eq!(doc.scene().states_in(Some(group)).count(), 2);
        });
    }
}
