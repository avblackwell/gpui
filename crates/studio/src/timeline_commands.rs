//! Edits made in the Timeline view and from Properties. Each one is a single undoable
//! transaction that replaces the timeline.

use gpui::{App, Entity};
use scene::{
    ItemId, Keyframe, KeyframeGroup, Op, SceneDocument, Timeline, TimelineAnimation, TimelineId,
};

use crate::document::Document;

/// Adds a timeline running from frame 0 to 1000 with one animation that plays it in a
/// second, like Qt Design Studio's default, and shows it.
pub fn add_timeline(document: &Entity<Document>, cx: &mut App) -> Option<TimelineId> {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let free = |base: &str| {
            if scene.name_in_use(base) {
                scene.unique_name(base)
            } else {
                base.to_string()
            }
        };
        let mut timeline = Timeline::new(free("timeline"));
        let mut animation_name = free("timelineAnimation");
        if animation_name == timeline.name {
            animation_name = format!("{animation_name}A");
        }
        timeline
            .animations
            .push(TimelineAnimation::new(animation_name, 0., 1000.));
        let id = timeline.id;
        let index = scene.timelines().len();
        let label = format!("Add timeline {}", timeline.name);
        doc.transact(label, None, cx, |tx| {
            tx.apply(Op::AddTimeline { timeline, index })
        })
        .ok()?;
        doc.set_timeline(Some(id), cx);
        Some(id)
    })
}

pub fn remove_timeline(document: &Entity<Document>, id: TimelineId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let Some(name) = doc.scene().timeline(id).map(|t| t.name.clone()) else {
            return;
        };
        let _ = doc.transact(format!("Delete timeline {name}"), None, cx, |tx| {
            tx.apply(Op::RemoveTimeline { id })
        });
    });
}

/// Applies `edit` to a copy of the timeline and records it if anything changed.
pub fn edit_timeline(
    document: &Entity<Document>,
    id: TimelineId,
    label: &str,
    edit: impl FnOnce(&mut Timeline, &SceneDocument),
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let Some(mut timeline) = doc.scene().timeline(id).cloned() else {
            return;
        };
        edit(&mut timeline, doc.scene());
        if doc.scene().timeline(id) == Some(&timeline) {
            return;
        }
        let _ = doc.transact(label, None, cx, |tx| tx.apply(Op::SetTimeline { timeline }));
    });
}

/// Adds a keyframe for `prop` of `item` at the playhead with the value it shows now, on
/// the shown timeline, creating a timeline first if there is none.
pub fn insert_keyframe(document: &Entity<Document>, item: ItemId, prop: &str, cx: &mut App) {
    let timeline = match document.read(cx).timeline() {
        Some(id) => id,
        None => match add_timeline(document, cx) {
            Some(id) => id,
            None => return,
        },
    };
    let (frame, value) = {
        let doc = document.read(cx);
        (doc.frame(), doc.resolve(item, prop))
    };
    let Some(value) = value else { return };
    edit_timeline(
        document,
        timeline,
        &format!("Insert {prop} keyframe"),
        |t, _| t.set_keyframe(item, prop, frame, value),
        cx,
    );
}

/// The keyframes of every property of `item`, for pasting onto another item.
pub fn copy_keyframes(timeline: &Timeline, item: ItemId) -> Vec<(String, Vec<Keyframe>)> {
    timeline
        .groups
        .iter()
        .filter(|g| g.target == item)
        .map(|g| (g.property.clone(), g.keyframes.clone()))
        .collect()
}

/// Replaces `item`'s keyframes for the copied properties with the copied ones. Properties
/// the item's type does not have are skipped.
pub fn paste_keyframes(
    document: &Entity<Document>,
    timeline: TimelineId,
    item: ItemId,
    copied: &[(String, Vec<Keyframe>)],
    cx: &mut App,
) {
    edit_timeline(
        document,
        timeline,
        "Paste keyframes",
        |t, scene| {
            let info = scene.type_info(item);
            for (prop, keyframes) in copied {
                let fits = info
                    .and_then(|info| info.prop(prop))
                    .is_some_and(|spec| keyframes.iter().all(|k| spec.kind.accepts(&k.value)));
                if !fits {
                    continue;
                }
                t.groups
                    .retain(|g| !(g.target == item && &g.property == prop));
                t.groups.push(KeyframeGroup {
                    target: item,
                    property: prop.clone(),
                    keyframes: keyframes.clone(),
                });
            }
        },
        cx,
    );
}

/// Deletes the keyframes of `item`, of one property or of all of them.
pub fn delete_keyframes(
    document: &Entity<Document>,
    timeline: TimelineId,
    item: ItemId,
    prop: Option<&str>,
    cx: &mut App,
) {
    edit_timeline(
        document,
        timeline,
        "Delete keyframes",
        |t, _| {
            t.groups
                .retain(|g| !(g.target == item && prop.is_none_or(|p| g.property == p)))
        },
        cx,
    );
}

/// The frames of every keyframe in the timeline, sorted and unique: where previous and
/// next keyframe jump to.
pub fn keyframe_frames(timeline: &Timeline) -> Vec<f64> {
    let mut frames: Vec<f64> = timeline
        .groups
        .iter()
        .flat_map(|g| g.keyframes.iter().map(|k| k.frame))
        .collect();
    frames.sort_by(f64::total_cmp);
    frames.dedup_by(|a, b| scene::same_frame(*a, *b));
    frames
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

    fn id(document: &Entity<Document>, name: &str, cx: &mut TestAppContext) -> ItemId {
        document.read_with(cx, |doc, _| doc.scene().find_by_name(name).unwrap().id)
    }

    #[gpui::test]
    fn record_mode_writes_keyframes(cx: &mut TestAppContext) {
        let document = setup(cx);
        let logo = id(&document, "logo", cx);
        let base_x = document.read_with(cx, |doc, _| doc.resolve(logo, "x"));
        let timeline = cx.update(|cx| add_timeline(&document, cx)).unwrap();

        document.update(cx, |doc, cx| {
            doc.set_recording(true, cx);
            doc.set_frame(0., cx);
            doc.set_prop(logo, "x", Some(PropValue::Number(0.)), cx)
                .unwrap();
            doc.set_frame(100., cx);
            doc.set_prop(logo, "x", Some(PropValue::Number(100.)), cx)
                .unwrap();
            assert_eq!(
                doc.scene().resolve(logo, "x", None),
                base_x,
                "base untouched"
            );
            doc.set_frame(50., cx);
            assert_eq!(doc.resolve(logo, "x"), Some(PropValue::Number(50.)));
            assert_eq!(doc.undo_label(), Some("Set x keyframe"));

            // Not recording, an animated property still keyframes; others set values.
            doc.set_recording(false, cx);
            doc.set_prop(logo, "x", Some(PropValue::Number(70.)), cx)
                .unwrap();
            let group = doc
                .scene()
                .timeline(timeline)
                .unwrap()
                .group(logo, "x")
                .unwrap();
            assert_eq!(group.keyframes.len(), 3);
            doc.set_prop(logo, "y", Some(PropValue::Number(5.)), cx)
                .unwrap();
            assert_eq!(
                doc.scene().resolve(logo, "y", None),
                Some(PropValue::Number(5.))
            );

            // Undo takes the keyframes back.
            doc.undo(cx);
            doc.undo(cx);
            assert_eq!(
                doc.scene()
                    .timeline(timeline)
                    .unwrap()
                    .group(logo, "x")
                    .unwrap()
                    .keyframes
                    .len(),
                2
            );
        });
    }

    #[gpui::test]
    fn drags_while_recording_keyframe_once(cx: &mut TestAppContext) {
        let document = setup(cx);
        let logo = id(&document, "logo", cx);
        cx.update(|cx| add_timeline(&document, cx)).unwrap();
        document.update(cx, |doc, cx| {
            doc.set_recording(true, cx);
            doc.set_frame(200., cx);
            doc.begin_gesture("Move", cx);
            for n in 0..5 {
                let op = Op::SetProp {
                    id: logo,
                    state: None,
                    prop: "x".into(),
                    value: Some(PropValue::Number(n as f64)),
                };
                doc.preview(vec![op], cx).unwrap();
            }
            doc.commit_gesture(cx);
            let timeline = doc.scene().timeline(doc.timeline().unwrap()).unwrap();
            let group = timeline.group(logo, "x").unwrap();
            assert_eq!(group.keyframes.len(), 1);
            assert_eq!(group.keyframes[0].value, PropValue::Number(4.));
            doc.undo(cx);
            let timeline = doc.scene().timeline(doc.timeline().unwrap()).unwrap();
            assert!(timeline.groups.is_empty());
        });
    }

    #[gpui::test]
    fn copy_and_paste_keyframes(cx: &mut TestAppContext) {
        let document = setup(cx);
        let logo = id(&document, "logo", cx);
        let title = id(&document, "title", cx);
        let timeline = cx.update(|cx| add_timeline(&document, cx)).unwrap();
        cx.update(|cx| {
            insert_keyframe(&document, logo, "opacity", cx);
            insert_keyframe(&document, logo, "x", cx);
            let copied =
                copy_keyframes(document.read(cx).scene().timeline(timeline).unwrap(), logo);
            paste_keyframes(&document, timeline, title, &copied, cx);
            let t = document
                .read(cx)
                .scene()
                .timeline(timeline)
                .unwrap()
                .clone();
            assert!(t.group(title, "opacity").is_some());
            assert!(t.group(title, "x").is_some());
            delete_keyframes(&document, timeline, title, None, cx);
            let t = document.read(cx).scene().timeline(timeline).unwrap();
            assert!(t.group(title, "x").is_none());
            assert_eq!(keyframe_frames(t), vec![0.]);
        });
    }
}
