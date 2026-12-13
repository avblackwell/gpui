//! Qt Quick Controls on the canvas: implicit sizes, tab bars sharing their width, and
//! stacks showing their current page.

use scene::{Evaluator, SceneDocument, Vec2};

const FILE: &str = r##"import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: root
    width: 400
    height: 300

    CheckBox { id: empty }
    Dial { id: dial }
    Label { id: label; text: "Hello" }

    TabBar {
        id: bar
        width: 300
        TabButton { id: one; text: "One" }
        TabButton { id: two; text: "Two" }
        TabButton { id: three; text: "Three" }
    }

    StackLayout {
        id: stack
        width: 200
        height: 100
        currentIndex: 1
        Rectangle { id: first }
        Rectangle { id: second }
    }
}
"##;

#[test]
fn controls_size_themselves_and_bars_and_stacks_arrange_children() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let size = |n: &str| eval.geometry(id(n)).size;
    assert_eq!(size("empty"), Vec2 { x: 46., y: 40. });
    assert_eq!(size("dial"), Vec2 { x: 184., y: 184. });
    assert!(size("label").x > 0. && size("label").y > 0.);

    // Three tabs share the bar's 300 units, one unit apart.
    let tab = |n: &str| eval.geometry(id(n));
    assert_eq!(tab("one").origin.x, 0.);
    assert!((tab("two").origin.x - (298. / 3. + 1.)).abs() < 1e-9);
    assert!((tab("three").size.x - 298. / 3.).abs() < 1e-9);
    assert_eq!(tab("one").size.y, 40.);
    assert_eq!(size("bar").y, 40.);

    // Pages fill the stack; only the current one draws.
    assert_eq!(size("first"), Vec2 { x: 200., y: 100. });
    assert_eq!(eval.paint_order(id("stack")), vec![id("second")]);
}

/// Qt Design Studio's custom controls: a `QtQuick.Templates` button, qualified as `T`,
/// whose own children are its background and content item.
const TEMPLATE_BUTTON: &str = r##"import QtQuick
import QtQuick.Templates as T

T.Button {
    id: control
    width: implicitWidth
    height: implicitHeight
    implicitWidth: Math.max(buttonBackground ? buttonBackground.implicitWidth : 0, textItem.implicitWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(buttonBackground ? buttonBackground.implicitHeight : 0, textItem.implicitHeight + topPadding + bottomPadding)
    leftPadding: 4
    rightPadding: 4
    text: "My Button"

    background: buttonBackground
    Rectangle {
        id: buttonBackground
        implicitWidth: 100
        implicitHeight: 40
        radius: 2
        border.color: "#047eff"
    }

    contentItem: textItem
    Text {
        id: textItem
        text: control.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}
"##;

#[test]
fn template_controls_open_and_place_background_and_content() {
    let loaded = SceneDocument::from_qml(TEMPLATE_BUTTON).expect("a T.Button root opens");
    let doc = loaded.document;
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(root.type_name, "T.Button");
    assert!(doc.types().get("T.Button").unwrap().prop("text").is_some());
    assert!(doc.types().get("T.CheckBox").is_some());

    let eval = Evaluator::new(&doc, None);
    let id = |name: &str| doc.find_by_name(name).unwrap().id;
    let size = eval.geometry(doc.root()).size;
    assert_eq!((size.x, size.y), (100., 40.));
    let background = eval.geometry(id("buttonBackground"));
    assert_eq!(
        (background.origin.x, background.size.x, background.size.y),
        (0., 100., 40.)
    );
    let content = eval.geometry(id("textItem"));
    assert_eq!((content.origin.x, content.size.x), (4., 92.));
    assert_eq!((content.origin.y, content.size.y), (0., 40.));

    // Written back as it was read.
    assert_eq!(doc.to_qml(), TEMPLATE_BUTTON);

    // An instance of it as a component is as big as the button works out to.
    let info = scene::components::component_type("MyButton", &doc);
    assert_eq!(
        info.prop("width").unwrap().default,
        scene::PropValue::Number(100.)
    );
    assert_eq!(
        info.prop("height").unwrap().default,
        scene::PropValue::Number(40.)
    );
}

#[test]
fn qualified_imports_name_their_types() {
    let text = "import QtQuick as Q\nimport QtQuick.Controls as C\n\nQ.Rectangle {\n    width: 200\n    height: 100\n\n    C.Button {\n        text: \"Go\"\n    }\n}\n";
    let doc = SceneDocument::from_qml(text)
        .expect("qualified types open")
        .document;
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(root.type_name, "Q.Rectangle");
    let button = doc.item(root.children[0]).unwrap();
    assert_eq!(button.type_name, "C.Button");
    assert_eq!(doc.to_qml(), text);
}

/// A template's standard size bindings read the control's own paddings, insets and the
/// implicit sizes of its background and content item.
#[test]
fn template_size_bindings_read_control_properties() {
    let text = "import QtQuick\nimport QtQuick.Templates as T\n\nT.Button {\n    id: control\n    padding: 6\n    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset, implicitContentWidth + leftPadding + rightPadding)\n    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset, implicitContentHeight + topPadding + bottomPadding)\n    background: bg\n    contentItem: label\n    Rectangle {\n        id: bg\n        implicitWidth: 100\n        implicitHeight: 40\n    }\n    Text {\n        id: label\n        text: control.hovered ? \"Hover\" : \"Idle\"\n        width: control.availableWidth\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    let eval = scene::Evaluator::new(&doc, None);
    let root = doc.root();
    assert_eq!(eval.number(root, "implicitWidth"), Some(100.));
    assert_eq!(eval.number(root, "implicitHeight"), Some(40.));
    let label = doc.find_by_name("label").unwrap().id;
    assert_eq!(eval.text(label, "text").as_deref(), Some("Idle"));
    assert_eq!(eval.number(root, "availableWidth"), Some(88.));
    assert!(scene::diagnostics::check(&doc).is_empty(), "{:?}", scene::diagnostics::check(&doc));
}

/// A control's `background: Rectangle { ... }` and `contentItem: Text { ... }` are kept
/// as written, read as parts of their own and size a template.
#[test]
fn inline_background_and_content_item_are_parts() {
    let text = "import QtQuick\nimport QtQuick.Templates as T\n\nT.Button {\n    id: control\n    text: \"Go\"\n    padding: 4\n    implicitWidth: implicitBackgroundWidth\n    implicitHeight: Math.max(implicitBackgroundHeight, implicitContentHeight + topPadding + bottomPadding)\n    background: Rectangle {\n        implicitWidth: 120\n        implicitHeight: 30\n        color: \"teal\"\n    }\n    contentItem: Text {\n        text: control.text\n        font.pixelSize: 40\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    assert_eq!(doc.to_qml(), text);
    let root = doc.root();
    let eval = scene::Evaluator::new(&doc, None);
    let background = eval.bar_document(root, "background").unwrap();
    assert_eq!(background.item(background.root()).unwrap().type_name, "Rectangle");
    let content = eval.bar_document(root, "contentItem").unwrap();
    let label = content.root();
    assert_eq!(
        scene::Evaluator::new(&content, None).text(label, "text").as_deref(),
        Some("Go")
    );
    assert_eq!(eval.number(root, "implicitWidth"), Some(120.));
    assert!(eval.number(root, "implicitHeight").unwrap() > 40.);
}

/// A StackView's `initialItem: Page { ... }` is kept as written and read as a part.
#[test]
fn stack_view_initial_item_is_a_part() {
    let text = "import QtQuick\nimport QtQuick.Controls\n\nStackView {\n    width: 200\n    height: 100\n    initialItem: Rectangle {\n        color: \"pink\"\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    assert_eq!(doc.to_qml(), text);
    let eval = scene::Evaluator::new(&doc, None);
    let page = eval.bar_document(doc.root(), "initialItem").unwrap();
    assert_eq!(page.item(page.root()).unwrap().type_name, "Rectangle");
}

/// A Dialog or Popup file opens with its own root, while a popup inside another object
/// stays as written text, since it isn't drawn until it opens.
#[test]
fn popup_roots_open_and_inner_popups_stay_as_text() {
    let text = "import QtQuick\nimport QtQuick.Controls\n\nDialog {\n    width: 300\n    height: 200\n    title: \"Settings\"\n    Label {\n        id: label\n        text: \"Hi\"\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    assert_eq!(doc.item(doc.root()).unwrap().type_name, "Dialog");
    assert!(doc.find_by_name("label").is_some());
    assert_eq!(doc.to_qml(), text);

    let text = "import QtQuick\nimport QtQuick.Controls\n\nItem {\n    width: 300\n    height: 200\n    Popup {\n        id: popup\n        Rectangle {\n            id: inside\n        }\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    assert!(doc.find_by_name("inside").is_none());
    assert_eq!(doc.to_qml(), text);
}

/// An object whose `{` is on the next line is read as an object; a style module's
/// controls (`Fusion.TextField`) are known; a Menu lists its MenuItems one under another;
/// and an inline component based on a `QtObject` draws nothing without a warning.
#[test]
fn next_line_braces_style_controls_and_menu_items() {
    let text = "import QtQuick\nimport QtQuick.Controls.Fusion as Fusion\n\nItem {\n    width: 200\n    height: 100\n    component Theme: QtObject {\n        property color text: \"black\"\n    }\n    Theme {\n        id: theme\n    }\n    MouseArea\n    {\n        id: area\n        anchors.fill: parent\n    }\n    Fusion.TextField {\n        id: field\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    assert!(doc.find_by_name("area").is_some());
    assert!(doc.find_by_name("field").is_some());
    assert_eq!(scene::diagnostics::check(&doc), vec![]);
    assert_eq!(doc.to_qml(), text);

    let text = "import QtQuick\nimport QtQuick.Controls\n\nMenu {\n    width: 160\n    MenuItem {\n        id: open\n        text: \"Open\"\n    }\n    MenuItem {\n        id: save\n        text: \"Save\"\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    let eval = Evaluator::new(&doc, None);
    let open = eval.geometry(doc.find_by_name("open").unwrap().id);
    let save = eval.geometry(doc.find_by_name("save").unwrap().id);
    assert_eq!(open.size.y, 40.);
    assert!(save.origin.y >= open.origin.y + 40.);
}

/// A `LayoutItemProxy` in a layout places its `target` where the layout puts the proxy,
/// reading the target's `Layout` properties unless the proxy sets its own, while a
/// hidden layout's proxies place nothing.
#[test]
fn layout_item_proxies_place_their_targets() {
    let text = "import QtQuick\nimport QtQuick.Layouts\n\nItem {\n    id: root\n    width: 300\n    height: 200\n    Rectangle {\n        id: display\n        Layout.fillWidth: true\n        Layout.fillHeight: true\n    }\n    Rectangle {\n        id: pad\n        width: 100\n        height: 80\n    }\n    ColumnLayout {\n        id: portrait\n        anchors.fill: parent\n        spacing: 0\n        LayoutItemProxy {\n            target: display\n        }\n        LayoutItemProxy {\n            target: pad\n            Layout.alignment: Qt.AlignHCenter\n        }\n    }\n    RowLayout {\n        id: landscape\n        anchors.fill: parent\n        visible: false\n        LayoutItemProxy {\n            target: pad\n        }\n    }\n}\n";
    let doc = SceneDocument::from_qml(text).unwrap().document;
    assert_eq!(doc.to_qml(), text);
    let eval = Evaluator::new(&doc, None);
    let display = eval.geometry(doc.find_by_name("display").unwrap().id);
    let pad = eval.geometry(doc.find_by_name("pad").unwrap().id);
    assert_eq!((display.origin.x, display.origin.y), (0., 0.));
    assert_eq!((display.size.x, display.size.y), (300., 120.));
    assert_eq!((pad.origin.x, pad.origin.y), (100., 120.));
    assert_eq!((pad.size.x, pad.size.y), (100., 80.));
    assert!(scene::diagnostics::check(&doc).is_empty());
}
