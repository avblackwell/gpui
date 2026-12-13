//! Edits made in the States and Transitions views. Each one is a single undoable
//! transaction, and removing a state also clears what refers to it, so the removal can
//! never leave a dangling `extend`, default state or transition endpoint.

use gpui::{App, Entity};
use scene::{
    Animation, Expr, Op, OpError, SceneDocument, State, StateId, StateMatch, Transition,
    TransitionId,
};

use crate::document::Document;

/// Adds a state after the others, with no changes yet, and starts editing in it.
pub fn add_state(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let state = State::new(doc.scene().unique_state_name("state1"));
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
        let Some(index) = scene.state_index(id) else {
            return;
        };
        let Some(new_index) = index
            .checked_add_signed(delta)
            .filter(|ix| *ix < scene.states().len())
        else {
            return;
        };
        let name = scene.states()[index].name.clone();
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
    scene
        .states()
        .iter()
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
        states.clear();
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
}
