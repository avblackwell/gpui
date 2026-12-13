//! Timelines: keyframes, animations and state bindings, and how they read from and write
//! to QML.

use scene::{
    Easing, Op, OpError, PropValue, Rgba, SceneDocument, State, StateTimeline, Timeline,
    TimelineAnimation,
};

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

/// A file as Qt Design Studio writes a timeline bound to states.
const DESIGN_STUDIO: &str = r##"import QtQuick
import QtQuick.Timeline 1.0

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: box
        x: 10
        width: 100
        height: 100
        color: "#41cd52"
    }

    Timeline {
        id: timeline
        animations: [
            TimelineAnimation {
                id: intro
                running: true
                loops: 1
                duration: 1000
                to: 1000
                from: 0
                onFinished: root.state = "done"
            }
        ]
        startFrame: 0
        endFrame: 1000
        enabled: true

        KeyframeGroup {
            target: box
            property: "x"
            Keyframe {
                value: 10
                frame: 0
            }
            Keyframe {
                easing.bezierCurve: [0.25, 0.1, 0.25, 1, 1, 1]
                value: 250
                frame: 500
            }
        }

        KeyframeGroup {
            target: box
            property: "color"
            Keyframe {
                value: "#000000"
                frame: 0
            }
            Keyframe {
                easing.type: Easing.InOutQuad
                value: "#ffffff"
                frame: 1000
            }
        }
    }
    states: [
        State {
            name: "done"
            PropertyChanges {
                target: timeline
                enabled: true
                currentFrame: 1000
            }
        }
    ]
}
"##;

#[test]
fn reads_design_studio_timelines() {
    let doc = load(DESIGN_STUDIO);
    let [timeline] = doc.timelines() else {
        panic!("one timeline")
    };
    let box_id = doc.find_by_name("box").unwrap().id;
    let done = doc.find_state("done").unwrap().id;
    assert_eq!(timeline.name, "timeline");
    assert_eq!((timeline.start_frame, timeline.end_frame), (0., 1000.));
    assert_eq!(timeline.animations.len(), 1);
    let intro = &timeline.animations[0];
    assert!(intro.running);
    assert_eq!(intro.finished_state, Some(done));
    assert_eq!(timeline.states, vec![(done, StateTimeline::Frame(1000.))]);

    let x = timeline.group(box_id, "x").unwrap();
    assert_eq!(x.keyframes.len(), 2);
    assert_eq!(
        x.keyframes[1].easing,
        Easing::Bezier(vec![0.25, 0.1, 0.25, 1., 1., 1.])
    );
    assert_eq!(
        doc.animated_value(timeline.id, 0., box_id, "x"),
        Some(PropValue::Number(10.))
    );
    let mid = doc
        .animated_value(timeline.id, 250., box_id, "x")
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!(mid > 130. && mid < 250., "eased: {mid}");
    assert_eq!(
        doc.animated_value(timeline.id, 1000., box_id, "color"),
        Some(PropValue::Color(Rgba::rgb(0xffffff)))
    );
}

#[test]
fn unchanged_timelines_save_as_read() {
    let doc = load(DESIGN_STUDIO);
    assert_eq!(doc.to_qml(), DESIGN_STUDIO);
}

#[test]
fn edited_timelines_round_trip() {
    let mut doc = load(DESIGN_STUDIO);
    let box_id = doc.find_by_name("box").unwrap().id;
    let mut timeline = doc.timelines()[0].clone();
    timeline.set_keyframe(box_id, "x", 750., PropValue::Number(300.));
    timeline.set_keyframe(box_id, "opacity", 0., PropValue::Number(0.5));
    timeline.animations[0].ping_pong = true;
    timeline.animations[0].loops = -1;
    doc.apply(Op::SetTimeline { timeline }).unwrap();
    let text = doc.to_qml();
    assert!(text.contains("loops: Animation.Infinite"), "{text}");
    assert!(text.contains("pingPong: true"));
    assert!(text.contains("frame: 750"));
    let again = load(&text);
    assert_eq!(again, doc);
    assert_eq!(again.to_qml(), text, "stable");
}

#[test]
fn new_timelines_add_the_import() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    let mut timeline = Timeline::new("timeline");
    timeline.set_keyframe(doc.root(), "opacity", 0., PropValue::Number(0.));
    timeline.set_keyframe(doc.root(), "opacity", 100., PropValue::Number(1.));
    timeline
        .animations
        .push(TimelineAnimation::new("timelineAnimation", 0., 1000.));
    doc.apply(Op::AddTimeline { timeline, index: 0 }).unwrap();
    let text = doc.to_qml();
    assert!(text.contains("import QtQuick.Timeline 1.0"), "{text}");
    let again = load(&text);
    assert_eq!(again.to_qml(), text);
    let root = again.root();
    assert_eq!(
        again.animated_value(again.timelines()[0].id, 50., root, "opacity"),
        Some(PropValue::Number(0.5))
    );
}

#[test]
fn state_bindings_round_trip() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    let state = State::new("open");
    let state_id = state.id;
    doc.apply(Op::AddState { state, index: 0 }).unwrap();
    let mut timeline = Timeline::new("timeline");
    timeline
        .animations
        .push(TimelineAnimation::new("openAnimation", 0., 1000.));
    timeline
        .states
        .push((state_id, StateTimeline::Animation("openAnimation".into())));
    doc.apply(Op::AddTimeline { timeline, index: 0 }).unwrap();
    let text = doc.to_qml();
    assert!(text.contains("target: openAnimation"), "{text}");
    let again = load(&text);
    assert_eq!(
        again.timelines()[0].states,
        vec![(
            again.find_state("open").unwrap().id,
            StateTimeline::Animation("openAnimation".into())
        )]
    );

    // A state a timeline names cannot be removed.
    assert!(matches!(
        doc.apply(Op::RemoveState { id: state_id }),
        Err(OpError::StateInUse(_))
    ));
}

#[test]
fn names_are_shared_with_items() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    assert!(matches!(
        doc.apply(Op::AddTimeline {
            timeline: Timeline::new("root"),
            index: 0
        }),
        Err(OpError::DuplicateName(_))
    ));
    doc.apply(Op::AddTimeline {
        timeline: Timeline::new("timeline"),
        index: 0,
    })
    .unwrap();
    assert!(doc.name_in_use("timeline"));
    assert_eq!(doc.unique_name("timeline"), "timeline1");
}

#[test]
fn timelines_the_editor_cannot_read_are_kept_as_text() {
    let text = "import QtQuick\nimport QtQuick.Timeline 1.0\n\nRectangle {\n    id: root\n\n    Timeline {\n        id: timeline\n        onEnabledChanged: console.log(enabled)\n    }\n}\n";
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert_eq!(loaded.warnings.len(), 1);
    assert!(loaded.document.timelines().is_empty());
    assert_eq!(loaded.document.to_qml(), text);
}

#[test]
fn undo_restores_timelines() {
    let mut doc = load(DESIGN_STUDIO);
    let start = doc.clone();
    let id = doc.timelines()[0].id;
    let inverse = doc.apply(Op::RemoveTimeline { id }).unwrap();
    assert!(doc.timelines().is_empty());
    doc.apply(inverse).unwrap();
    assert_eq!(doc, start);
}
