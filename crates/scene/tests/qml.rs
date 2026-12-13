//! Reading and writing QML: round trips, preserving hand-written files and where edits
//! land.

use std::collections::BTreeMap;
use std::sync::Arc;

use scene::{
    sample, Expr, Item, ItemId, LoadError, Op, OpError, PropKind, PropSpec, PropValue, Rect, Rgba,
    SceneDocument, State, Subtree, TypeRegistry, Vec2,
};

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

/// The document's content with items keyed by name instead of id, so documents can be
/// compared across a save and load, which derives new ids.
fn content(doc: &SceneDocument) -> String {
    let name = |id: ItemId| doc.item(id).map_or("?".into(), |item| item.name.clone());
    let show = |value: &PropValue| match value {
        PropValue::ItemRef(id) => format!("ItemRef({})", name(*id)),
        other => format!("{other:?}"),
    };
    let mut out = String::new();
    for (id, depth) in doc.flatten() {
        let item = doc.item(id).unwrap();
        out += &format!("{}{} {}\n", "  ".repeat(depth), item.type_name, item.name);
        for (prop, value) in &item.props {
            out += &format!("{}  .{prop} = {}\n", "  ".repeat(depth), show(value));
        }
    }
    for state in doc.states() {
        out += &format!("state {} when {:?}\n", state.name, state.when);
        let overrides: BTreeMap<_, _> = state
            .overrides
            .iter()
            .map(|((id, prop), value)| ((name(*id), prop.clone()), show(value)))
            .collect();
        for ((item, prop), value) in overrides {
            out += &format!("  {item}.{prop} = {value}\n");
        }
    }
    out
}

#[test]
fn sample_round_trips() {
    let doc = sample::screen01();
    let text = doc.to_qml();
    let loaded = load(&text);
    assert_eq!(content(&loaded), content(&doc));
    assert_eq!(loaded.to_qml(), text, "saving is deterministic");
    assert_eq!(loaded.revision(), 0);
    assert!(text
        .starts_with("import QtQuick\nimport QtQuick.Controls\n\nRectangle {\n    id: screen01\n"));
    assert!(text.contains("        color: \"#41cd52\"\n"), "{text}");
    assert!(!text.contains("clip"), "unset properties are not written");
}

#[test]
fn ids_are_derived_from_qml_ids() {
    let text = sample::screen01().to_qml();
    let a = load(&text);
    let b = load(&text);
    assert_eq!(a, b, "the same file loads with the same ids");
    let title = a.find_by_name("title").unwrap();
    assert_eq!(title.id, ItemId::from_qml_id("title"));
}

#[test]
fn every_value_kind_round_trips() {
    let root_item = Item::new("Item", "root");
    let root = root_item.id;
    // The built-in types have no Point, Size, Rect or ItemRef properties, so register a
    // type that has one of each.
    let mut types = TypeRegistry::builtin();
    let mut info = types.get("Item").unwrap().clone();
    info.name = "Everything";
    for (name, kind, default) in [
        ("point", PropKind::Point, PropValue::Point(Vec2::default())),
        ("size", PropKind::Size, PropValue::Size(Vec2::default())),
        ("rect", PropKind::Rect, PropValue::Rect(Rect::default())),
        ("target", PropKind::ItemRef, PropValue::ItemRef(root)),
    ] {
        info.props.push(PropSpec {
            name,
            label: name,
            group: "Test",
            kind,
            default,
        });
    }
    types.register(info);
    let types = Arc::new(types);
    let mut doc = SceneDocument::with_types(types.clone(), root_item);

    let item = Item::new("Everything", "everything")
        .with_prop("x", PropValue::Number(-1.25))
        .with_prop("y", PropValue::Number(0.1 + 0.2))
        .with_prop("point", PropValue::Point(Vec2 { x: 1., y: 2. }))
        .with_prop("size", PropValue::Size(Vec2 { x: 3., y: 4. }))
        .with_prop(
            "rect",
            PropValue::Rect(Rect {
                origin: Vec2 { x: 5., y: 6. },
                size: Vec2 { x: 7., y: 8. },
            }),
        )
        .with_prop("target", PropValue::ItemRef(root))
        .with_prop("width", PropValue::Binding(Expr::new("parent.width / 2")))
        .with_prop(
            "height",
            PropValue::Binding(Expr::new("{\n    return 3\n}")),
        );
    let text_item = Item::new("Text", "label")
        .with_prop("text", PropValue::String("quote \" and\nnewline".into()))
        .with_prop("font.pixelSize", PropValue::Int(18))
        .with_prop("font.bold", PropValue::Bool(true))
        .with_prop(
            "color",
            PropValue::Color(Rgba::from_hex("#80ff0000").unwrap()),
        )
        .with_prop("horizontalAlignment", PropValue::Enum("AlignRight".into()));
    let image = Item::new("Image", "picture")
        .with_prop("source", PropValue::Url("images/a b.png".into()))
        .with_prop("fillMode", PropValue::Enum("PreserveAspectFit".into()));
    let label = text_item.id;
    for (index, item) in [item, text_item, image].into_iter().enumerate() {
        doc.apply(Op::InsertItem {
            subtree: Subtree::single(item),
            parent: root,
            index,
        })
        .unwrap();
    }
    let mut state = State::new("wide");
    state.when = Some(Expr::new("root.width > 600"));
    state
        .overrides
        .insert((label, "text".into()), PropValue::String("Wide".into()));
    doc.apply(Op::AddState { state, index: 0 }).unwrap();

    let text = doc.to_qml();
    assert!(
        text.contains("horizontalAlignment: Text.AlignRight"),
        "{text}"
    );
    assert!(text.contains("point: Qt.point(1, 2)"), "{text}");
    assert!(text.contains("y: 0.30000000000000004"), "{text}");
    let loaded = SceneDocument::from_qml_with_types(&text, types)
        .unwrap()
        .document;
    assert_eq!(content(&loaded), content(&doc));
    assert_eq!(loaded.to_qml(), text);
}

/// A hand-written file in the editor's formatting, using things the model does not
/// interpret.
const HAND_WRITTEN: &str = r##"// Login screen
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as Controls

Rectangle {
    id: root
    width: 640.0 // design width
    height: 480
    color: "red"
    property bool busy: false
    signal submitted(string name)

    function reset() {
        name.text = ""
    }

    // The header
    Rectangle {
        id: header
        width: parent.width
        height: 48
        anchors.top: parent.top
        Behavior on height { NumberAnimation { duration: 200 } }
    }
    TapHandler {
        onTapped: root.submitted(name.text)
    }
    Text {
        text: qsTr("Welcome")
        font.pixelSize: 18
    }
    Controls.TextField {
        id: name
    }
    states: [
        State {
            name: "busy"
            when: root.busy
            PropertyChanges {
                target: header
                color: "#808080"
            }
        }
    ]
    transitions: Transition {
        NumberAnimation { properties: "opacity" }
    }
}

/*##^##
Designer {
    D{i:0;formeditorZoom:0.5}
}
##^##*/
"##;

#[test]
fn hand_written_file_saves_unchanged() {
    let doc = load(HAND_WRITTEN);
    assert_eq!(doc.to_qml(), HAND_WRITTEN);

    // What the model sees: four items, one of them without an id. `Controls.TextField`
    // is a TextField through the qualified import.
    let rows: Vec<_> = doc
        .flatten()
        .into_iter()
        .map(|(id, _)| doc.item(id).unwrap().name.clone())
        .collect();
    assert_eq!(rows, ["root", "header", "text1", "name"]);
    assert_eq!(
        doc.find_by_name("name").unwrap().type_name,
        "Controls.TextField"
    );
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(root.props["width"], PropValue::Number(640.));
    assert_eq!(
        root.props["color"],
        PropValue::Binding(Expr::new("\"red\""))
    );
    let header = doc.find_by_name("header").unwrap();
    assert_eq!(
        header.props["width"],
        PropValue::Binding(Expr::new("parent.width"))
    );
    let text = doc.find_by_name("text1").unwrap();
    assert_eq!(
        text.props["text"],
        PropValue::Binding(Expr::new("qsTr(\"Welcome\")"))
    );
    assert_eq!(doc.states().len(), 1);
    assert_eq!(doc.states()[0].when, Some(Expr::new("root.busy")));
}

fn set(doc: &mut SceneDocument, name: &str, prop: &str, value: PropValue) {
    let id = doc.find_by_name(name).unwrap().id;
    doc.apply(Op::SetProp {
        id,
        state: None,
        prop: prop.into(),
        value: Some(value),
    })
    .unwrap();
}

#[test]
fn edits_change_only_their_lines() {
    let mut doc = load(HAND_WRITTEN);
    set(&mut doc, "root", "width", PropValue::Number(800.));
    set(
        &mut doc,
        "header",
        "color",
        PropValue::Color(Rgba::rgb(0x41cd52)),
    );
    set(&mut doc, "text1", "x", PropValue::Number(24.));
    let header = doc.find_by_name("header").unwrap().id;
    let root = doc.root();
    // Moving the header after the text swaps the two child places; the TapHandler between
    // them stays where it was.
    doc.apply(Op::MoveItem {
        id: header,
        new_parent: root,
        index: 1,
    })
    .unwrap();

    let expected = HAND_WRITTEN
        .replace("width: 640.0 // design width", "width: 800 // design width")
        .replace(
            "    Text {\n        text: qsTr(\"Welcome\")\n        font.pixelSize: 18\n    }\n",
            "    @HEADER@",
        )
        .replace(
            "    // The header\n    Rectangle {\n        id: header\n        width: parent.width\n        height: 48\n        anchors.top: parent.top\n        Behavior on height { NumberAnimation { duration: 200 } }\n    }\n",
            "    // The header\n    Text {\n        text: qsTr(\"Welcome\")\n        font.pixelSize: 18\n        x: 24\n    }\n",
        )
        .replace(
            "    @HEADER@",
            "    Rectangle {\n        id: header\n        width: parent.width\n        height: 48\n        color: \"#41cd52\"\n        anchors.top: parent.top\n        Behavior on height { NumberAnimation { duration: 200 } }\n    }\n",
        );
    assert_eq!(doc.to_qml(), expected);
}

#[test]
fn generated_ids_are_written_only_when_needed() {
    let mut doc = load(HAND_WRITTEN);
    let text1 = doc.find_by_name("text1").unwrap().id;
    let busy = doc.states()[0].id;
    doc.apply(Op::SetProp {
        id: text1,
        state: Some(busy),
        prop: "opacity".into(),
        value: Some(PropValue::Number(0.5)),
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains("    Text {\n        id: text1\n        text: qsTr"),
        "{text}"
    );
    assert!(
        text.contains(
            "PropertyChanges {\n                target: text1\n                opacity: 0.5\n"
        ),
        "{text}"
    );

    let mut doc = load(HAND_WRITTEN);
    doc.apply(Op::RenameItem {
        id: text1,
        name: "welcome".into(),
    })
    .unwrap();
    assert!(doc.to_qml().contains("    Text {\n        id: welcome\n"));
}

#[test]
fn removed_and_new_content() {
    let mut doc = load(HAND_WRITTEN);
    let header = doc.find_by_name("header").unwrap().id;
    doc.apply(Op::RemoveItem { id: header }).unwrap();
    let id = doc.find_by_name("root").unwrap().id;
    doc.apply(Op::InsertItem {
        subtree: Subtree::single(
            Item::new("Image", "logo").with_prop("source", PropValue::Url("logo.png".into())),
        ),
        parent: id,
        index: 1,
    })
    .unwrap();
    let text = doc.to_qml();
    // Children fill the child places in order: the text takes the header's place and the
    // new image the text's, so the TapHandler stays between them. `Controls.TextField` is
    // not a registered type, so it is kept as text. The state that changed the header
    // loses its changes but stays.
    assert!(
        text.contains(
            "    }\n    Image {\n        id: logo\n        source: \"logo.png\"\n    }\n    Controls.TextField {"
        ),
        "{text}"
    );
    assert!(text.contains("    // The header\n    Text {\n"), "{text}");
    assert!(
        text.contains("            when: root.busy\n        }\n    ]\n"),
        "{text}"
    );
}

#[test]
fn other_formatting_is_kept_until_edited() {
    // While unchanged, everything stays as written. An edit rewrites only the object it
    // is in, and inside it only the line it touches.
    let text = "import QtQuick\nRectangle { id: r; width: 10\n  Text { font { pixelSize: 12; bold: true } text: \"a\" }\n}\n";
    let mut doc = load(text);
    let label = doc.find_by_name("text1").unwrap();
    assert_eq!(label.props["font.pixelSize"], PropValue::Int(12));
    assert_eq!(label.props["font.bold"], PropValue::Bool(true));
    assert_eq!(doc.to_qml(), text);
    let r = doc.find_by_name("r").unwrap().id;
    doc.apply(Op::SetProp {
        id: r,
        state: None,
        prop: "width".into(),
        value: Some(PropValue::Number(20.)),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert_eq!(
        saved,
        "import QtQuick\nRectangle {\n    id: r\n    width: 20\n  Text { font { pixelSize: 12; bold: true } text: \"a\" }\n}\n"
    );
    assert_eq!(load(&saved).to_qml(), saved);
}

#[test]
fn qt6_property_changes_are_read() {
    let text = "import QtQuick\nItem {\n    id: root\n    Text { id: label }\n    states: State {\n        name: \"on\"\n        PropertyChanges { label.text: \"On\"; label.font.bold: true }\n    }\n}\n";
    let doc = load(text);
    let state = &doc.states()[0];
    let label = ItemId::from_qml_id("label");
    assert_eq!(
        state.overrides[&(label, "text".to_string())],
        PropValue::String("On".into())
    );
    assert_eq!(
        state.overrides[&(label, "font.bold".to_string())],
        PropValue::Bool(true)
    );
    // Unchanged, it saves as it was. Edited, it is written in the classic form, which
    // Qt 5 and Qt 6 both read.
    assert_eq!(doc.to_qml(), text);
    let state = state.id;
    let mut doc = doc;
    doc.apply(Op::SetProp {
        id: label,
        state: Some(state),
        prop: "text".into(),
        value: Some(PropValue::String("On!".into())),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert!(saved.contains("PropertyChanges {\n                target: label\n                text: \"On!\"\n                font.bold: true\n"), "{saved}");
    assert_eq!(content(&load(&saved)), content(&doc));
}

#[test]
fn unsupported_states_are_kept_as_text() {
    let text = "import QtQuick\nItem {\n    id: root\n    Item {\n        id: box\n    }\n    states: [\n        State {\n            name: \"left\"\n            AnchorChanges { target: box; anchors.left: root.left }\n        }\n    ]\n}\n";
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.document.states().is_empty());
    assert_eq!(loaded.warnings.len(), 1);
    assert!(
        loaded.warnings[0].starts_with("Line 7:"),
        "{:?}",
        loaded.warnings
    );
    assert_eq!(loaded.document.to_qml(), text);
}

#[test]
fn rejects_bad_files() {
    assert!(matches!(
        SceneDocument::from_qml("import QtQuick\nRectangle {\n    width: (1\n}\n"),
        Err(LoadError::Syntax {
            line: 4,
            column: 1,
            ..
        })
    ));
    assert_eq!(
        SceneDocument::from_qml("import QtQuick\nGizmo {}\n").unwrap_err(),
        LoadError::UnsupportedRoot("Gizmo".into())
    );
    assert_eq!(
        SceneDocument::from_qml("Item {\n    Item { id: a }\n    Item { id: a }\n}\n").unwrap_err(),
        LoadError::Invalid(OpError::DuplicateName("a".into()))
    );
    assert!(matches!(
        SceneDocument::from_qml("Item {\n    Item { id: Bad }\n}\n").unwrap_err(),
        LoadError::Invalid(OpError::InvalidName(name)) if name == "Bad"
    ));
    let err = SceneDocument::from_qml("Item {\n    x: 'open\n}\n").unwrap_err();
    assert_eq!(err.to_string(), "line 2, column 8: unclosed string");
}

/// A project's `App.qml` and hand-written apps have a window as their root.
#[test]
fn windows_open_as_the_root() {
    let app = "import QtQuick\nimport UntitledProject\n\nWindow {\n    width: 640\n    height: 480\n\n    visible: true\n    title: \"UntitledProject\"\n\n    Rectangle {\n        id: content\n        anchors.fill: parent\n    }\n}\n";
    let doc = load(app);
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(root.type_name, "Window");
    let eval = scene::Evaluator::new(&doc, None);
    let content = eval.geometry(doc.find_by_name("content").unwrap().id);
    assert_eq!((content.size.x, content.size.y), (640., 480.));
    assert_eq!(doc.to_qml(), app);

    let controls = "import QtQuick\nimport QtQuick.Controls\n\nApplicationWindow {\n    id: window\n    width: 480\n    height: 640\n    color: \"#202020\"\n}\n";
    let doc = load(controls);
    assert_eq!(doc.item(doc.root()).unwrap().type_name, "ApplicationWindow");
    assert_eq!(doc.to_qml(), controls);
}

/// A window's and a page's `header` and `footer` are drawn as bars, and the content fills
/// the space between them.
#[test]
fn window_bars_hold_the_content_between_them() {
    let text = "import QtQuick\nimport QtQuick.Controls\n\nApplicationWindow {\n    id: window\n    width: 480\n    height: 640\n    title: qsTr(\"Settings\")\n\n    header: ToolBar {\n        Label {\n            text: window.title\n        }\n    }\n    footer: Rectangle { height: 30 }\n\n    Rectangle {\n        id: content\n        anchors.fill: parent\n    }\n}\n";
    let doc = load(text);
    let root = doc.root();
    let header = scene::Evaluator::new(&doc, None)
        .bar_document(root, "header")
        .unwrap();
    assert_eq!(header.item(header.root()).unwrap().type_name, "ToolBar");
    let label = header.items().find(|i| i.type_name == "Label").unwrap().id;
    let eval = scene::Evaluator::new(&header, None);
    assert_eq!(eval.text(label, "text").as_deref(), Some("Settings"));

    let eval = scene::Evaluator::new(&doc, None);
    assert_eq!(eval.bars(root), [0., 40., 30.]);
    let content = eval.geometry(doc.find_by_name("content").unwrap().id);
    // Children are placed in the content area, which starts below the header.
    assert_eq!(eval.content_offset(root).y, 40.);
    assert_eq!(
        (content.origin.y, content.size.x, content.size.y),
        (0., 480., 570.)
    );
    assert_eq!(doc.to_qml(), text);

    let page = "import QtQuick\nimport QtQuick.Controls\n\nPage {\n    width: 300\n    height: 200\n    header: Label {\n        text: \"Title\"\n        height: 24\n    }\n\n    Rectangle {\n        id: body\n        anchors.fill: parent\n    }\n}\n";
    let doc = load(page);
    let eval = scene::Evaluator::new(&doc, None);
    let body = eval.geometry(doc.find_by_name("body").unwrap().id);
    assert_eq!(eval.content_offset(doc.root()).y, 24.);
    assert_eq!((body.origin.y, body.size.y), (0., 176.));
    assert_eq!(doc.to_qml(), page);
}

/// `Logic.label(3)` with `import "logic.js" as Logic` asks the canvas's script host.
#[test]
fn imported_script_functions_are_called() {
    struct Host;
    impl scene::eval::TextMeasure for Host {
        fn measure(&self, text: &str, font: &scene::eval::Font, wrap: Option<f64>) -> Vec2 {
            scene::eval::ApproximateMeasure.measure(text, font, wrap)
        }
        fn call_script(
            &self,
            file: &str,
            function: &str,
            args: &[scene::Value],
        ) -> Option<scene::Value> {
            (file == "logic.js" && function == "label")
                .then(|| scene::Value::String(format!("Item {}", args[0].to_text())))
        }
    }
    let text = "import QtQuick\nimport \"logic.js\" as Logic\n\nItem {\n    Text {\n        id: label\n        text: Logic.label(3)\n    }\n}\n";
    let doc = load(text);
    assert_eq!(
        doc.script_imports(),
        [("logic.js".to_string(), "Logic".to_string())]
    );
    let id = doc.find_by_name("label").unwrap().id;
    let eval = scene::Evaluator::with_measure(&doc, None, &Host);
    assert_eq!(eval.text(id, "text").as_deref(), Some("Item 3"));
    assert_eq!(doc.to_qml(), text);
}

/// Objects written on one line stay on it until they are edited.
#[test]
fn one_line_objects_save_on_one_line() {
    let text = "import QtQuick\nimport QtQuick.Controls\n\nRow {\n    Rectangle { color: \"pink\" }\n    Page { Label { text: \"Swipe\" } }\n    Label {\n        id: plain\n        text: \"Plain\"\n    }\n}\n";
    let mut doc = load(text);
    assert_eq!(doc.to_qml(), text);
    let label = doc
        .items()
        .find(|item| item.type_name == "Label" && item.name != "plain")
        .unwrap()
        .id;
    doc.apply(Op::SetProp {
        id: label,
        state: None,
        prop: "text".into(),
        value: Some(PropValue::String("Changed".into())),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert!(saved.contains("    Rectangle { color: \"pink\" }\n"), "{saved}");
    assert!(
        saved.contains("    Page {\n        Label {\n            text: \"Changed\"\n        }\n    }\n"),
        "{saved}"
    );
}

/// `x: 1; y: 2` lines and `font { ... }` blocks are written back as they were until one of
/// their properties changes; then only that line or block takes the editor's style.
#[test]
fn members_written_together_save_as_written() {
    let text = "import QtQuick\n\nItem {\n    Rectangle {\n        id: card\n        width: 160; height: 90\n        border { width: 2; color: \"red\" }\n        radius: 4\n    }\n    Text {\n        id: title\n        x: 10; y: 20\n        font {\n            bold: true\n            pixelSize: 16\n        }\n        text: \"Hi\"\n    }\n    Image { x: 200; y: 10; source: \"a.png\"\n        opacity: 0.5 }\n}\n";
    let mut doc = load(text);
    assert_eq!(doc.to_qml(), text);

    let card = doc.find_by_name("card").unwrap().id;
    doc.apply(Op::SetProp {
        id: card,
        state: None,
        prop: "height".into(),
        value: Some(PropValue::Number(100.)),
    })
    .unwrap();
    // A new property goes after the members written together, which stay.
    let title = doc.find_by_name("title").unwrap().id;
    doc.apply(Op::SetProp {
        id: title,
        state: None,
        prop: "color".into(),
        value: Some(PropValue::Color(scene::Rgba::rgb(0x0000ff))),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert!(
        saved.contains("        width: 160\n        height: 100\n        border { width: 2; color: \"red\" }\n"),
        "{saved}"
    );
    assert!(saved.contains("        x: 10; y: 20\n        font {\n            bold: true\n"), "{saved}");
    assert!(saved.contains("    Image { x: 200; y: 10; source: \"a.png\"\n        opacity: 0.5 }\n"), "{saved}");
    assert_eq!(content(&load(&saved)), content(&doc));
}

/// Real files' quirks save unchanged: semicolons, `id : x`, `source:"x"`, comments at
/// column 0, comments after a closing brace, `Type{` and odd indentation.
#[test]
fn hand_written_quirks_save_unchanged() {
    let text = "import QtQuick\n\nItem{\n    id : root\n    visible: true;\n//! [snippet]\n    Image {\n        source:\"a.png\" // the logo\n    } // Image\n   Rectangle {\n      width: 10\n   }\n    signal picked();\n}\n";
    let mut doc = load(text);
    assert_eq!(doc.to_qml(), text);
    // An edit inside one object leaves the rest alone.
    let rect = doc.items().find(|i| i.type_name == "Rectangle").unwrap().id;
    doc.apply(Op::SetProp {
        id: rect,
        state: None,
        prop: "width".into(),
        value: Some(PropValue::Number(12.)),
    })
    .unwrap();
    let saved = doc.to_qml();
    assert!(saved.contains("    visible: true;\n//! [snippet]\n    Image {\n        source:\"a.png\" // the logo\n    } // Image\n"), "{saved}");
    assert!(saved.contains("width: 12"), "{saved}");
}

/// QML strings may run over several lines, with or without a `\` before the line break.
#[test]
fn strings_over_several_lines_are_read() {
    let text = "import QtQuick\n\nText {\n    id: help\n    text: \"\\\nOne \\\ntwo\nthree\"\n}\n";
    let doc = load(text);
    let eval = scene::Evaluator::new(&doc, None);
    let help = doc.find_by_name("help").unwrap().id;
    assert_eq!(eval.text(help, "text").as_deref(), Some("One two\nthree"));
    assert_eq!(doc.to_qml(), text);
    assert!(SceneDocument::from_qml("import QtQuick\nText { text: \"open\n}\n").is_err());
}
