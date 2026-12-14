//! Running designs: handlers, functions, bindings, timers and states, with no Qt.

use runtime::Runtime;
use scene::{ItemId, SceneDocument, Value};
use serde_json::json;

fn load(text: &str) -> SceneDocument {
    SceneDocument::from_qml(text).unwrap().document
}

fn id(doc: &SceneDocument, name: &str) -> ItemId {
    doc.find_by_name(name)
        .unwrap_or_else(|| panic!("no {name}"))
        .id
}

fn quiet(runtime: &mut Runtime) {
    let messages = runtime.take_messages();
    assert!(messages.is_empty(), "{messages:#?}");
}

#[test]
fn a_click_runs_the_handler_and_breaks_the_binding() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 100
    color: area.pressed ? "red" : "blue"
    property int count: 0

    Text {
        id: label
        text: "Clicked " + root.count + " times"
    }

    MouseArea {
        id: area
        anchors.fill: parent
        onClicked: {
            root.count += 1
            label.x = 50
        }
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (root, label, area) = (doc.root(), id(&doc, "label"), id(&doc, "area"));
    assert_eq!(
        rt.value(label, "text"),
        Value::String("Clicked 0 times".into())
    );
    assert!(rt.handles(area, "clicked"));
    rt.emit(area, "clicked", &[json!({"x": 1, "y": 1})]);
    rt.emit(area, "clicked", &[json!({"x": 1, "y": 1})]);
    quiet(&mut rt);
    assert_eq!(rt.value(root, "count"), Value::Number(2.));
    // The evaluator's own binding follows the value code wrote.
    assert_eq!(
        rt.value(label, "text"),
        Value::String("Clicked 2 times".into())
    );
    assert_eq!(rt.value(label, "x"), Value::Number(50.));
    rt.input(area, "pressed", json!(true));
    assert_eq!(
        rt.value(root, "color").to_color(),
        Some(scene::Rgba::rgb(0xff0000))
    );
}

#[test]
fn functions_run_from_handlers_and_bindings() {
    let doc = load(
        r#"import QtQuick

Item {
    id: root
    width: 300
    height: 200
    property real speed: 10
    function double(v: real): real { return v * 2 }
    function reset() { speed = 0 }

    Text {
        id: label
        text: "Speed " + double(root.speed)
    }

    MouseArea {
        id: area
        onClicked: root.reset()
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (label, area) = (id(&doc, "label"), id(&doc, "area"));
    assert_eq!(rt.value(label, "text"), Value::String("Speed 20".into()));
    rt.emit(area, "clicked", &[json!({})]);
    quiet(&mut rt);
    // The binding read `speed`, so it ran again when the handler changed it.
    assert_eq!(rt.value(label, "text"), Value::String("Speed 0".into()));
}

#[test]
fn signals_change_handlers_and_completed_run() {
    let doc = load(
        r#"import QtQuick

Item {
    id: root
    property int level: 1
    property string log: ""
    signal picked(int index, string name)
    onPicked: log = log + name + index
    onLevelChanged: log = log + "L" + level
    Component.onCompleted: { level = 3; picked(7, "a") }

    Item {
        id: child
        Component.onCompleted: console.log("child ready", root.level)
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    let root = doc.root();
    let messages = rt.take_messages();
    assert_eq!(messages, ["child ready 3"]);
    assert_eq!(rt.value(root, "level"), Value::Number(3.));
    // The change handler runs once things settle, after the signal's own handler.
    assert_eq!(rt.value(root, "log"), Value::String("a7L3".into()));
}

#[test]
fn connections_and_states_follow_signals() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 100
    height: 100
    color: "white"
    state: ""

    MouseArea {
        id: area
        anchors.fill: parent
    }

    Connections {
        target: area
        function onClicked(mouse) { root.state = root.state === "on" ? "" : "on" }
    }

    states: [
        State {
            name: "on"
            PropertyChanges {
                target: root
                color: "green"
            }
        }
    ]
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (root, area) = (doc.root(), id(&doc, "area"));
    assert!(rt.handles(area, "clicked"));
    rt.emit(area, "clicked", &[json!({})]);
    quiet(&mut rt);
    let on = doc.states().iter().find(|s| s.name == "on").unwrap().id;
    assert_eq!(rt.state(), Some(on));
    assert_eq!(
        rt.value(root, "color").to_color(),
        Some(scene::Rgba::rgb(0x008000))
    );
    rt.emit(area, "clicked", &[json!({})]);
    assert_eq!(rt.state(), None);
}

#[test]
fn when_conditions_pick_the_state() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 100
    height: 100
    property bool active: false
    color: "white"

    states: [
        State {
            name: "active"
            when: root.active
            PropertyChanges {
                target: root
                color: "red"
            }
        }
    ]
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    assert_eq!(rt.state(), None);
    rt.input(doc.root(), "active", json!(true));
    quiet(&mut rt);
    assert_eq!(
        rt.value(doc.root(), "state"),
        Value::String("active".into())
    );
}

#[test]
fn timers_fire_as_the_clock_moves() {
    let doc = load(
        r#"import QtQuick

Item {
    id: root
    property int ticks: 0

    Text {
        id: label
        text: root.ticks
    }

    Timer {
        id: tick
        interval: 100
        running: root.ticks < 3
        repeat: true
        onTriggered: root.ticks++
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    assert!(rt.has_timers());
    // The first step starts the timer; then it fires every 100 ms until its binding
    // stops it.
    for _ in 0..10 {
        rt.advance(100.);
    }
    quiet(&mut rt);
    assert_eq!(rt.value(doc.root(), "ticks"), Value::Number(3.));
    assert!(!rt.timers_running());
    assert_eq!(rt.value(id(&doc, "label"), "text").to_text(), "3");
}

#[test]
fn imported_scripts_and_errors() {
    let dir = std::env::temp_dir().join(format!("runtime-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("logic.js"),
        ".pragma library\nfunction greet(name) {\n    return \"Hi \" + name;\n}\n",
    )
    .unwrap();
    let doc = load(
        r#"import QtQuick
import "logic.js" as Logic

Item {
    id: root
    Text {
        id: label
        text: Logic.greet("Ada")
    }
    MouseArea {
        id: area
        onClicked: missing.call()
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, Some(&dir));
    quiet(&mut rt);
    assert_eq!(
        rt.value(id(&doc, "label"), "text"),
        Value::String("Hi Ada".into())
    );
    rt.emit(id(&doc, "area"), "clicked", &[json!({})]);
    let messages = rt.take_messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].starts_with("error: area.onClicked"),
        "{messages:?}"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_file_is_not_changed() {
    let text = r#"import QtQuick

Item {
    id: root
    signal done
    function f() { return 1 }
    onDone: console.log("done")

    Timer {
        interval: 10
    }
}
"#;
    let doc = load(text);
    let _ = Runtime::new(&doc, None);
    assert_eq!(doc.to_qml(), text);
    let script = doc.item_script(doc.root());
    assert_eq!(script.signals, ["signal done"]);
    assert_eq!(script.functions, ["function f() { return 1 }"]);
    assert_eq!(script.handlers.len(), 1);
    assert_eq!(script.timers.len(), 1);
}

#[test]
fn keys_go_to_the_focused_item_and_up_its_parents() {
    let doc = load(
        r#"import QtQuick

Item {
    id: root
    property string log: ""
    Keys.onPressed: (event) => { log = log + "root:" + event.text + " " }

    Rectangle {
        id: box
        focus: true
        Keys.onLeftPressed: x -= 10
        Keys.onPressed: (event) => {
            if (event.key === Qt.Key_Space) {
                root.log = root.log + "space "
                event.accepted = true
            }
        }
    }

    Item {
        id: other
        Keys.onReturnPressed: root.log = root.log + "other "
    }

    MouseArea {
        id: area
        onClicked: other.forceActiveFocus()
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (root, b) = (doc.root(), id(&doc, "box"));
    assert_eq!(rt.focused(), b);
    rt.key("Key_Left", "", 0, true);
    rt.key("Key_Space", " ", 0, true);
    // Not accepted by the box, so its parent hears it.
    rt.key("Key_A", "a", 0, true);
    quiet(&mut rt);
    assert_eq!(rt.value(b, "x"), Value::Number(-10.));
    assert_eq!(rt.value(root, "log"), Value::String("space root:a ".into()));
    rt.emit(id(&doc, "area"), "clicked", &[json!({})]);
    assert_eq!(rt.focused(), id(&doc, "other"));
    rt.key("Key_Return", "\r", 0, true);
    quiet(&mut rt);
    assert_eq!(
        rt.value(root, "log"),
        Value::String("space root:a other ".into())
    );
}

fn number(rt: &Runtime, id: ItemId, prop: &str) -> f64 {
    rt.value(id, prop).as_number().unwrap()
}

#[test]
fn transitions_animate_state_changes() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: box
        width: 100
        height: 100
        x: 0
    }

    MouseArea {
        id: area
        onClicked: root.state = root.state === "moved" ? "" : "moved"
    }

    states: [
        State {
            name: "moved"
            PropertyChanges {
                target: box
                x: 200
            }
        }
    ]

    transitions: [
        Transition {
            NumberAnimation {
                properties: "x"
                duration: 200
            }
        }
    ]
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (b, area) = (id(&doc, "box"), id(&doc, "area"));
    assert!(rt.needs_clock());
    rt.emit(area, "clicked", &[json!({})]);
    // The state changed, but the box starts where it was.
    assert_eq!(rt.value(doc.root(), "state"), Value::String("moved".into()));
    assert_eq!(number(&rt, b, "x"), 0.);
    rt.advance(100.);
    assert_eq!(number(&rt, b, "x"), 100.);
    rt.advance(100.);
    rt.advance(16.);
    assert_eq!(number(&rt, b, "x"), 200.);
    // Back, halfway, then reversed while still moving: it turns from where it is.
    rt.emit(area, "clicked", &[json!({})]);
    rt.advance(100.);
    assert_eq!(number(&rt, b, "x"), 100.);
    rt.emit(area, "clicked", &[json!({})]);
    rt.advance(100.);
    assert_eq!(number(&rt, b, "x"), 150.);
    quiet(&mut rt);
}

#[test]
fn animation_objects_run_and_signal() {
    let doc = load(
        r##"import QtQuick

Item {
    id: root
    property string log: ""

    Rectangle {
        id: box
        width: 10
        height: 10
        NumberAnimation on opacity {
            from: 0
            to: 1
            duration: 100
        }
    }

    SequentialAnimation {
        id: seq
        running: false
        onStarted: root.log = root.log + "start "
        onFinished: root.log = root.log + "done "
        NumberAnimation {
            target: box
            property: "x"
            to: 50
            duration: 100
        }
        PauseAnimation {
            duration: 50
        }
        ScriptAction {
            script: root.log = root.log + "script "
        }
        ColorAnimation {
            target: box
            property: "color"
            to: "#ffffff"
            duration: 100
        }
    }

    MouseArea {
        id: area
        onClicked: seq.start()
    }
}
"##,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let b = id(&doc, "box");
    rt.advance(50.);
    assert!((number(&rt, b, "opacity") - 0.5).abs() < 1e-9);
    rt.advance(60.);
    assert_eq!(number(&rt, b, "opacity"), 1.);
    rt.emit(id(&doc, "area"), "clicked", &[json!({})]);
    rt.advance(1.);
    rt.advance(49.);
    assert!((number(&rt, b, "x") - 25.).abs() < 1.);
    for _ in 0..20 {
        rt.advance(16.);
    }
    quiet(&mut rt);
    assert_eq!(number(&rt, b, "x"), 50.);
    assert_eq!(
        rt.value(b, "color").to_color(),
        Some(scene::Rgba::rgb(0xffffff))
    );
    assert_eq!(
        rt.value(doc.root(), "log"),
        Value::String("start script done ".into())
    );
    assert_eq!(rt.value(id(&doc, "seq"), "running"), Value::Bool(false));
}

#[test]
fn behaviors_animate_changes() {
    let doc = load(
        r#"import QtQuick

Item {
    id: root

    Rectangle {
        id: box
        width: 10
        height: 10
        x: 0
        Behavior on x {
            NumberAnimation {
                duration: 100
            }
        }
    }

    MouseArea {
        id: area
        onClicked: box.x = 100
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let b = id(&doc, "box");
    rt.emit(id(&doc, "area"), "clicked", &[json!({})]);
    assert_eq!(number(&rt, b, "x"), 0.);
    rt.advance(50.);
    assert_eq!(number(&rt, b, "x"), 50.);
    rt.advance(60.);
    assert_eq!(number(&rt, b, "x"), 100.);
    quiet(&mut rt);
}

#[test]
fn timeline_animations_play_and_switch_state() {
    let doc = load(
        r##"import QtQuick
import QtQuick.Timeline 1.0

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: box
        x: 0
        width: 100
        height: 100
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
                value: 0
                frame: 0
            }
            Keyframe {
                value: 200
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
"##,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let b = id(&doc, "box");
    assert!(rt.needs_clock());
    rt.advance(250.);
    assert_eq!(rt.timeline().map(|t| t.1), Some(250.));
    assert_eq!(number(&rt, b, "x"), 50.);
    rt.advance(800.);
    assert_eq!(rt.timeline().map(|t| t.1), Some(1000.));
    assert_eq!(number(&rt, b, "x"), 200.);
    assert_eq!(rt.value(doc.root(), "state"), Value::String("done".into()));
    quiet(&mut rt);
}

#[test]
fn list_models_change_from_code() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 200
    property string first: fruits.count > 0 ? fruits.get(0).name : ""

    ListModel {
        id: fruits
        ListElement { name: "Apple"; cost: 2 }
        ListElement { name: "Pear"; cost: 3 }
    }

    ListView {
        id: list
        width: 200
        height: 200
        model: fruits
        delegate: Text { text: name }
    }

    MouseArea {
        id: area
        anchors.fill: parent
        onClicked: {
            fruits.append({ name: "Plum", cost: 4 })
            fruits.remove(0)
            fruits.setProperty(0, "name", "Quince")
        }
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (root, fruits, area) = (doc.root(), id(&doc, "fruits"), id(&doc, "area"));
    assert_eq!(rt.value(root, "first"), Value::String("Apple".into()));
    rt.emit(area, "clicked", &[json!({})]);
    quiet(&mut rt);
    assert_eq!(rt.value(root, "first"), Value::String("Quince".into()));
    assert_eq!(rt.value(fruits, "count"), Value::Number(2.));
    let lists = rt.lists();
    let (_, elements) = lists.iter().find(|(id, _)| *id == fruits).unwrap();
    let names: Vec<_> = elements
        .iter()
        .map(|e| e.iter().find(|(r, _)| r == "name").unwrap().1.clone())
        .collect();
    assert_eq!(names, ["\"Quince\"", "\"Plum\""]);
}

#[test]
fn grouped_handlers_and_accepted_keys() {
    let doc = load(
        r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 200
    height: 200
    property int moves: 0

    RangeSlider {
        id: range
        first.onMoved: root.moves += 1
    }

    Item {
        id: box
        focus: true
        Keys.onReturnPressed: root.moves += 10
    }
}
"#,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let (root, range) = (doc.root(), id(&doc, "range"));
    assert!(rt.handles(range, "first.moved"));
    rt.emit(range, "first.moved", &[]);
    assert!(rt.key("Key_Return", "\r", 0, true));
    assert!(!rt.key("Key_A", "a", 0, true));
    quiet(&mut rt);
    assert_eq!(rt.value(root, "moves"), Value::Number(11.));
}

#[test]
fn qt_helpers_that_designs_use() {
    let doc = load(
        r##"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 200
    property string a: ""
    property string b: ""
    property string c: ""
    property string d: ""
    property string e: ""
    property string f: ""
    property bool g: false

    Component.onCompleted: {
        var when = new Date(2026, 0, 5, 14, 7, 9)
        a = qsTr("%1 of %2").arg(3).arg(10)
        b = Qt.formatDate(when, "dddd d MMMM yyyy")
        c = Qt.formatTime(when, "hh:mm AP")
        d = Qt.darker("#808080", 2)
        e = Qt.lighter("#404040")
        f = (1234.5).toLocaleString(Qt.locale(), 'f', 1)
        g = Qt.colorEqual("red", "#ffff0000")
    }
}
"##,
    );
    let mut rt = Runtime::new(&doc, None);
    quiet(&mut rt);
    let root = doc.root();
    let text = |rt: &Runtime, p: &str| rt.value(root, p).to_text();
    assert_eq!(text(&rt, "a"), "3 of 10");
    assert_eq!(text(&rt, "b"), "Monday 5 January 2026");
    assert_eq!(text(&rt, "c"), "02:07 PM");
    assert_eq!(text(&rt, "d"), "#404040");
    assert_eq!(text(&rt, "e"), "#606060");
    assert_eq!(text(&rt, "f"), "1,234.5");
    assert_eq!(rt.value(root, "g"), Value::Bool(true));
}

#[test]
fn objects_made_from_code_run() {
    let doc = load(
        r#"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    property string made: ""
    property int clicks: 0
    Component {
        id: card
        Rectangle {
            width: 20
            height: 30
            signal hit
            onHit: root.clicks += 1
        }
    }
    function make() {
        var a = card.createObject(root, { width: 25 })
        a.hit()
        var b = Qt.createQmlObject('import QtQuick; Rectangle { width: 5; height: 5 }', root)
        made = a.width + "x" + a.height + " " + b.width + "x" + b.height
        b.destroy()
    }
}
"#,
    );
    let root = doc.root();
    let mut runtime = Runtime::new(&doc, None);
    quiet(&mut runtime);
    runtime.invoke(root, "make");
    let messages = runtime.take_messages();
    assert_eq!(
        runtime.value(root, "made"),
        Value::String("25x30 5x5".into()),
        "{messages:?}"
    );
    assert_eq!(runtime.value(root, "clicks"), Value::Number(1.));
    assert_eq!(runtime.instances().len(), 1, "the second one is destroyed");
}
