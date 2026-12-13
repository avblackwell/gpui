use std::time::{Duration, Instant};

use scene::{
    sample, Gesture, History, Item, Op, OpError, PropValue, SceneDocument, State, Subtree,
};

fn id_of(doc: &SceneDocument, name: &str) -> scene::ItemId {
    doc.find_by_name(name).unwrap().id
}

#[test]
fn resolve_prefers_state_then_base_then_default() {
    let doc = sample::screen01();
    let button = id_of(&doc, "submitButton");
    let pressed = doc.states()[0].id;
    assert_eq!(
        doc.resolve(button, "opacity", None),
        Some(PropValue::Number(1.))
    );
    assert_eq!(
        doc.resolve(button, "opacity", Some(pressed)),
        Some(PropValue::Number(0.7))
    );
    assert_eq!(
        doc.resolve(button, "width", Some(pressed)),
        Some(PropValue::Number(120.))
    );
    assert_eq!(
        doc.resolve(button, "enabled", None),
        Some(PropValue::Bool(true))
    );
    assert_eq!(doc.resolve(button, "nonsense", None), None);
}

#[test]
fn remove_captures_subtree_and_state_overrides() {
    let mut doc = sample::screen01();
    let start = doc.clone();
    let content = id_of(&doc, "content");
    let inverse = doc.apply(Op::RemoveItem { id: content }).unwrap();
    assert!(doc.find_by_name("submitButton").is_none());
    assert!(doc.states()[0].overrides.is_empty());
    doc.apply(inverse).unwrap();
    assert_eq!(doc, start);
}

#[test]
fn invalid_ops_leave_document_unchanged() {
    let mut doc = sample::screen01();
    let start = doc.clone();
    let root = doc.root();
    let header = id_of(&doc, "header");
    let title = id_of(&doc, "title");
    let x = |value| Op::SetProp {
        id: title,
        state: None,
        prop: "x".into(),
        value,
    };

    assert_eq!(
        doc.apply(Op::RemoveItem { id: root }),
        Err(OpError::RootItem)
    );
    assert_eq!(
        doc.apply(Op::MoveItem {
            id: header,
            new_parent: title,
            index: 0
        }),
        Err(OpError::Cycle)
    );
    assert_eq!(
        doc.apply(Op::RenameItem {
            id: title,
            name: "header".into()
        }),
        Err(OpError::DuplicateName("header".into()))
    );
    assert!(matches!(
        doc.apply(Op::RenameItem {
            id: title,
            name: "Title".into()
        }),
        Err(OpError::InvalidName(_))
    ));
    assert!(matches!(
        doc.apply(x(Some(PropValue::Bool(true)))),
        Err(OpError::WrongKind { .. })
    ));
    assert!(matches!(
        doc.apply(Op::SetProp {
            id: title,
            state: None,
            prop: "radius".into(),
            value: None
        }),
        Err(OpError::UnknownProp { .. })
    ));
    // A failing op in the middle of a batch rolls back the ones before it.
    let batch = [x(Some(PropValue::Number(5.))), Op::RemoveItem { id: root }];
    assert_eq!(doc.apply_all(batch), Err(OpError::RootItem));
    assert_eq!(doc, start);
}

#[test]
fn move_within_same_parent_round_trips() {
    let mut doc = sample::screen01();
    let start = doc.clone();
    let root = doc.root();
    let header = id_of(&doc, "header");
    let inverse = doc
        .apply(Op::MoveItem {
            id: header,
            new_parent: root,
            index: 2,
        })
        .unwrap();
    assert_eq!(doc.index_in_parent(header), Some(2));
    doc.apply(inverse).unwrap();
    assert_eq!(doc, start);
}

#[test]
fn history_undo_redo_and_coalescing() {
    let mut doc = sample::screen01();
    let start = doc.clone();
    let title = id_of(&doc, "title");
    let mut history: History<&'static str> = History::new();
    let t0 = Instant::now();
    let set_x = |doc: &mut SceneDocument, x: f64| {
        doc.apply_all([Op::SetProp {
            id: title,
            state: None,
            prop: "x".into(),
            value: Some(PropValue::Number(x)),
        }])
        .unwrap()
    };

    // Three quick edits of the same property coalesce into one step.
    for (i, x) in [10., 11., 12.].into_iter().enumerate() {
        let applied = set_x(&mut doc, x);
        history.record(
            &mut doc,
            "Set x",
            applied,
            "a",
            "b",
            true,
            t0 + Duration::from_millis(100 * i as u64),
        );
    }
    assert_eq!(history.undo_len(), 1);
    // After a pause, a new step starts.
    let applied = set_x(&mut doc, 20.);
    history.record(
        &mut doc,
        "Set x",
        applied,
        "b",
        "c",
        true,
        t0 + Duration::from_secs(5),
    );
    assert_eq!(history.undo_len(), 2);

    let restored = history.undo(&mut doc).unwrap().unwrap();
    assert_eq!(restored.meta, "b");
    assert_eq!(doc.resolve(title, "x", None), Some(PropValue::Number(12.)));
    let restored = history.undo(&mut doc).unwrap().unwrap();
    assert_eq!(restored.meta, "a");
    assert_eq!(doc, start);
    assert!(history.undo(&mut doc).unwrap().is_none());

    history.redo(&mut doc).unwrap();
    let restored = history.redo(&mut doc).unwrap().unwrap();
    assert_eq!(restored.meta, "c");
    assert_eq!(doc.resolve(title, "x", None), Some(PropValue::Number(20.)));

    // A new edit clears redo.
    history.undo(&mut doc).unwrap();
    let applied = doc
        .apply_all([Op::RenameItem {
            id: title,
            name: "heading".into(),
        }])
        .unwrap();
    history.record(
        &mut doc,
        "Rename",
        applied,
        "x",
        "y",
        true,
        t0 + Duration::from_secs(9),
    );
    assert!(!history.can_redo());
}

#[test]
fn gesture_previews_replace_each_other() {
    let mut doc = sample::screen01();
    let start = doc.clone();
    let logo = id_of(&doc, "logo");
    let mut history: History<()> = History::new();
    let x = |x: f64| Op::SetProp {
        id: logo,
        state: None,
        prop: "x".into(),
        value: Some(PropValue::Number(x)),
    };

    let mut gesture = Gesture::begin("Move", ());
    for step in 1..=5 {
        let changes = gesture.preview(&mut doc, [x(step as f64)]).unwrap();
        assert!(changes.touched.contains(&logo));
    }
    // A failing preview keeps the previous one.
    let root = doc.root();
    assert!(gesture
        .preview(&mut doc, [Op::RemoveItem { id: root }])
        .is_err());
    assert_eq!(doc.resolve(logo, "x", None), Some(PropValue::Number(5.)));
    assert!(!history.can_undo(), "previews record nothing");

    assert!(gesture.commit(&mut history, &mut doc, (), Instant::now()));
    assert_eq!(history.undo_len(), 1);
    history.undo(&mut doc).unwrap();
    assert_eq!(doc, start);

    let mut gesture = Gesture::begin("Move", ());
    gesture.preview(&mut doc, [x(99.)]).unwrap();
    gesture.cancel(&mut doc);
    assert_eq!(doc, start);
}

#[test]
fn insert_validates_names_and_types() {
    let mut doc = sample::screen01();
    let root = doc.root();
    let insert = |item: Item| Op::InsertItem {
        subtree: Subtree::single(item),
        parent: root,
        index: 0,
    };
    assert_eq!(
        doc.apply(insert(Item::new("Blob", "blob1"))),
        Err(OpError::UnknownType("Blob".into()))
    );
    assert_eq!(
        doc.apply(insert(Item::new("Rectangle", "header"))),
        Err(OpError::DuplicateName("header".into()))
    );
    let name = doc.unique_name("Rectangle");
    assert_eq!(name, "rectangle1");
    doc.apply(insert(Item::new("Rectangle", name))).unwrap();
    assert_eq!(doc.unique_name("Rectangle"), "rectangle2");

    let state = State::new("pressed");
    assert_eq!(
        doc.apply(Op::AddState { state, index: 0 }),
        Err(OpError::DuplicateName("pressed".into()))
    );
}
