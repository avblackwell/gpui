//! Applies random op sequences, undoes them all and checks the document is back where it
//! started; then redoes them all and checks it matches the end state. This catches broken
//! inverses before the UI does.

use std::time::{Duration, Instant};

use proptest::prelude::*;
use scene::{
    sample, Animation, Expr, Gesture, History, Item, ItemId, Op, PropKind, PropValue, Rect, Rgba,
    SceneDocument, State, StateMatch, Subtree, Transition, Vec2,
};

/// A random step, resolved against the document as it is when the step runs.
#[derive(Clone, Debug)]
struct Step {
    kind: u8,
    a: usize,
    b: usize,
    c: usize,
    v: i32,
}

fn step() -> impl Strategy<Value = Step> {
    (
        0u8..17,
        any::<usize>(),
        any::<usize>(),
        any::<usize>(),
        any::<i32>(),
    )
        .prop_map(|(kind, a, b, c, v)| Step { kind, a, b, c, v })
}

const TYPES: &[&str] = &["Rectangle", "Text", "Image", "Column", "Button"];

fn value_for(kind: PropKind, v: i32, doc: &SceneDocument) -> PropValue {
    match kind {
        PropKind::Number => PropValue::Number(v as f64 / 2.),
        PropKind::Int => PropValue::Int(v as i64),
        PropKind::Bool => PropValue::Bool(v % 2 == 0),
        PropKind::String => PropValue::String(format!("s{v}")),
        PropKind::Color => PropValue::Color(Rgba::rgb(v as u32 & 0xff_ffff)),
        PropKind::Point => PropValue::Point(Vec2 { x: v as f64, y: 1. }),
        PropKind::Size => PropValue::Size(Vec2 { x: 1., y: v as f64 }),
        PropKind::Rect => PropValue::Rect(Rect::default()),
        PropKind::Enum(names) => {
            PropValue::Enum(names[v.unsigned_abs() as usize % names.len()].into())
        }
        PropKind::Url => PropValue::Url(format!("u{v}")),
        PropKind::ItemRef => PropValue::ItemRef(doc.root()),
    }
}

/// A SetProp on a random property of a random item, sometimes unsetting it and sometimes
/// with a value of the wrong kind.
fn set_prop(doc: &SceneDocument, step: &Step, state: Option<scene::StateId>) -> Op {
    let ids = item_ids(doc);
    let id = ids[step.a % ids.len()];
    let info = doc.type_info(id).unwrap();
    let spec = &info.props[step.b % info.props.len()];
    let value = match step.v.rem_euclid(13) {
        0 => None,
        1 => Some(PropValue::Bool(true)), // wrong kind for most properties
        _ => Some(value_for(spec.kind, step.v, doc)),
    };
    Op::SetProp {
        id,
        state,
        prop: spec.name.into(),
        value,
    }
}

fn item_ids(doc: &SceneDocument) -> Vec<ItemId> {
    doc.flatten().into_iter().map(|(id, _)| id).collect()
}

fn op_for(doc: &SceneDocument, step: &Step) -> Option<Op> {
    let ids = item_ids(doc);
    let pick = |n: usize| ids[n % ids.len()];
    Some(match step.kind {
        0 => {
            let parent = pick(step.a);
            let type_name = TYPES[step.b % TYPES.len()];
            let name = if step.v % 7 == 0 {
                doc.item(pick(step.c)).unwrap().name.clone() // duplicate: must fail
            } else {
                doc.unique_name(type_name)
            };
            let len = doc.item(parent).unwrap().children.len();
            Op::InsertItem {
                subtree: Subtree::single(Item::new(type_name, name)),
                parent,
                index: step.c % (len + 2), // sometimes out of range
            }
        }
        1 => Op::RemoveItem { id: pick(step.a) },
        2 => {
            let new_parent = pick(step.b);
            let len = doc.item(new_parent).unwrap().children.len();
            Op::MoveItem {
                id: pick(step.a),
                new_parent,
                index: step.c % (len + 1),
            }
        }
        3 => set_prop(doc, step, None),
        4 => {
            let states = doc.states();
            if states.is_empty() {
                return None;
            }
            let state = states[step.c % states.len()].id;
            set_prop(doc, step, Some(state))
        }
        5 => {
            let name = if step.v % 5 == 0 {
                doc.item(pick(step.b)).unwrap().name.clone()
            } else {
                format!("n{}", step.v.unsigned_abs())
            };
            Op::RenameItem {
                id: pick(step.a),
                name,
            }
        }
        6 => {
            let mut state = State::new(format!("s{}", step.v.unsigned_abs() % 4));
            let id = pick(step.a);
            state
                .overrides
                .insert((id, "x".into()), PropValue::Number(step.b as f64 % 100.));
            Op::AddState {
                state,
                index: step.c % (doc.states().len() + 1),
            }
        }
        7 => {
            let states = doc.states();
            if states.is_empty() {
                return None;
            }
            Op::RemoveState {
                id: states[step.a % states.len()].id,
            }
        }
        // Kinds 8 and 9 are gestures and batches, see the test.
        10 => {
            let states = doc.states();
            if states.is_empty() {
                return None;
            }
            let state = &states[step.a % states.len()];
            let extend = match step.b % 3 {
                0 => None,
                _ => Some(states[step.c % states.len()].id), // sometimes a cycle
            };
            Op::EditState {
                id: state.id,
                name: format!("s{}", step.v.unsigned_abs() % 4),
                when: (step.v % 2 == 0).then(|| Expr::new("true")),
                extend,
            }
        }
        11 => {
            let states = doc.states();
            if states.is_empty() {
                return None;
            }
            Op::MoveState {
                id: states[step.a % states.len()].id,
                index: step.c % (states.len() + 1),
            }
        }
        12 => {
            let states = doc.states();
            let state =
                (!states.is_empty() && step.v % 3 != 0).then(|| states[step.a % states.len()].id);
            Op::SetDefaultState { state }
        }
        13 => {
            let mut transition = Transition::new(
                (step.v % 2 == 0).then(|| format!("transition{}", step.v.unsigned_abs() % 3)),
            );
            if let Some(state) = doc.states().first() {
                transition.to = StateMatch::States(vec![Some(state.id)]);
            }
            transition
                .animations
                .push(Animation::new(pick(step.b), "x"));
            Op::AddTransition {
                transition,
                index: step.c % (doc.transitions().len() + 1),
            }
        }
        14 => {
            let transitions = doc.transitions();
            if transitions.is_empty() {
                return None;
            }
            let mut transition = transitions[step.a % transitions.len()].clone();
            if step.v % 3 == 0 {
                return Some(Op::RemoveTransition { id: transition.id });
            }
            transition.reversible = !transition.reversible;
            if let Some(animation) = transition.animations.first_mut() {
                animation.delay = step.c as u32 % 500;
            }
            Op::SetTransition { transition }
        }
        // A few module names, some already imported, so both ops sometimes fail.
        15 | 16 => {
            const MODULES: [&str; 4] = [
                "QtQuick",
                "QtQuick.Layouts",
                "Qt5Compat.GraphicalEffects",
                "QtQuick.Shapes",
            ];
            let module = MODULES[step.a % MODULES.len()].to_string();
            if step.kind == 15 {
                Op::AddImport { module }
            } else {
                Op::RemoveImport { module }
            }
        }
        _ => return None,
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn undo_all_restores_start_and_redo_all_restores_end(steps in prop::collection::vec(step(), 1..60)) {
        let mut doc = sample::screen01();
        let start = doc.clone();
        let mut history: History<usize> = History::new();
        let mut now = Instant::now();

        for (n, step) in steps.iter().enumerate() {
            now += Duration::from_millis(step.c as u64 % 1000);
            match step.kind {
                // A gesture: a few previews, then commit or cancel.
                8 => {
                    let ids = item_ids(&doc);
                    let id = ids[step.a % ids.len()];
                    let before = doc.clone();
                    let mut gesture = Gesture::begin("Move", n);
                    for i in 0..3 {
                        let ops = [
                            Op::SetProp { id, state: None, prop: "x".into(), value: Some(PropValue::Number(i as f64)) },
                            Op::SetProp { id, state: None, prop: "y".into(), value: Some(PropValue::Number(step.v as f64)) },
                        ];
                        gesture.preview(&mut doc, ops).unwrap();
                    }
                    if step.v % 3 == 0 {
                        gesture.cancel(&mut doc);
                        prop_assert_eq!(&doc, &before);
                    } else {
                        gesture.commit(&mut history, &mut doc, n, now);
                    }
                }
                // A multi-op transaction, all or nothing.
                9 => {
                    let ops: Vec<Op> = (0..3)
                        .filter_map(|i| op_for(&doc, &Step { kind: (step.b as u8).wrapping_add(i) % 8, ..step.clone() }))
                        .collect();
                    let before = doc.clone();
                    match doc.apply_all(ops) {
                        Ok(applied) => history.record(&mut doc, "Batch", applied, n, n, true, now),
                        Err(_) => prop_assert_eq!(&doc, &before),
                    }
                }
                _ => {
                    let Some(op) = op_for(&doc, step) else { continue };
                    let before = doc.clone();
                    match doc.apply_all([op]) {
                        Ok(applied) => history.record(&mut doc, "Edit", applied, n, n, true, now),
                        Err(_) => prop_assert_eq!(&doc, &before),
                    }
                }
            }
        }

        let end = doc.clone();
        while history.can_undo() {
            history.undo(&mut doc).unwrap();
        }
        prop_assert_eq!(&doc, &start);
        while history.can_redo() {
            history.redo(&mut doc).unwrap();
        }
        prop_assert_eq!(&doc, &end);
    }
}

/// What a random editing session does at each step.
#[derive(Clone, Debug)]
enum Action {
    Edit(Step),
    Undo,
    Redo,
    Save,
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        6 => step().prop_map(Action::Edit),
        2 => Just(Action::Undo),
        1 => Just(Action::Redo),
        1 => Just(Action::Save),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Mixes edits, undo, redo and saves. Whenever the history says the document is
    /// clean it must equal what was saved, and every document survives a save and load.
    #[test]
    fn clean_means_saved_and_files_round_trip(
        actions in prop::collection::vec(action(), 1..60),
        limit in 1usize..8,
    ) {
        let mut doc = sample::screen01();
        let mut saved = doc.clone();
        let mut history: History<()> = History::with_limit(limit);
        let mut now = Instant::now();
        prop_assert!(!history.is_dirty());

        for action in actions {
            now += Duration::from_millis(300);
            match action {
                Action::Edit(step) => {
                    let Some(op) = op_for(&doc, &step) else { continue };
                    if let Ok(applied) = doc.apply_all([op]) {
                        // Coalescing is on, so rapid edits of one property merge.
                        history.record(&mut doc, "Edit", applied, (), (), true, now);
                    }
                }
                Action::Undo => { history.undo(&mut doc).unwrap(); }
                Action::Redo => { history.redo(&mut doc).unwrap(); }
                Action::Save => {
                    // Loading derives ids from names, so compare the text a reload saves.
                    let text = doc.to_qml();
                    let loaded = SceneDocument::from_qml(&text).unwrap().document;
                    prop_assert_eq!(loaded.to_qml(), text);
                    history.mark_saved();
                    saved = doc.clone();
                }
            }
            if !history.is_dirty() {
                prop_assert_eq!(&doc, &saved);
            }
        }
        let text = doc.to_qml();
        let loaded = SceneDocument::from_qml(&text).unwrap().document;
        prop_assert_eq!(loaded.to_qml(), text);
    }
}

#[test]
fn undo_back_to_the_save_point_is_clean() {
    let mut doc = sample::screen01();
    let mut history: History<()> = History::new();
    let title = doc.find_by_name("title").unwrap().id;
    let set_x = |doc: &mut SceneDocument, x: f64| {
        doc.apply_all([Op::SetProp {
            id: title,
            state: None,
            prop: "x".into(),
            value: Some(PropValue::Number(x)),
        }])
        .unwrap()
    };
    let now = Instant::now();

    let applied = set_x(&mut doc, 1.);
    history.record(&mut doc, "Set x", applied, (), (), true, now);
    assert!(history.is_dirty());
    history.mark_saved();
    assert!(!history.is_dirty());

    // Within the coalescing window, but the saved step is never merged into.
    let applied = set_x(&mut doc, 2.);
    history.record(&mut doc, "Set x", applied, (), (), true, now);
    assert!(history.is_dirty());
    history.undo(&mut doc).unwrap();
    assert!(!history.is_dirty());
    history.undo(&mut doc).unwrap();
    assert!(history.is_dirty(), "before the save point");
    history.redo(&mut doc).unwrap();
    assert!(!history.is_dirty(), "redo back to the save point");

    // A save that captured its position before a coalesced edit stays dirty.
    let applied = set_x(&mut doc, 3.);
    history.record(&mut doc, "Set x", applied, (), (), true, now);
    let position = history.position();
    let applied = set_x(&mut doc, 4.);
    history.record(&mut doc, "Set x", applied, (), (), true, now);
    history.mark_saved_at(position);
    assert!(history.is_dirty());
}
