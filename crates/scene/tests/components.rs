//! Project components: creating one from an item writes the item into a file of its own and
//! leaves an instance with its id and placement; the folder's components are read as types
//! whose defaults are the component's values; extraction that would break a reference is
//! refused.

use std::path::PathBuf;
use std::sync::Arc;

use scene::components::{
    component_type, extract, file_of, is_component, project_types, suggest_name,
};
use scene::{PropValue, SceneDocument, State, TypeRegistry};

const FILE: &str = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: header
        x: 20
        y: 30
        width: 200
        height: 40
        color: "#2d9cdb"

        Text {
            id: title
            text: "Hello"
            color: header.color
        }
    }

    Text {
        id: footer
        y: 260
        text: "Footer"
    }
}
"##;

/// A folder of its own under the system's temporary folder, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("scene-components-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn creating_a_component_moves_the_item_into_its_own_file() {
    let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
    let original = doc.clone();
    let header = doc.find_by_name("header").unwrap().id;
    let name = suggest_name(doc.item(header).unwrap(), doc.types(), None);
    assert_eq!(name, "Header");

    let made = extract(&doc, header, &name).unwrap();
    // The file holds the item and its children, but not where the instance goes.
    assert!(made.text.starts_with("import QtQuick\n"), "{}", made.text);
    assert!(
        made.text.contains("Rectangle {\n    id: header\n"),
        "{}",
        made.text
    );
    assert!(made.text.contains("text: \"Hello\""));
    assert!(!made.text.contains("x: 20"));
    assert!(!made.text.contains("y: 30"));
    assert!(made.text.contains("width: 200"));
    // The type takes the component's values as defaults.
    assert!(is_component(&made.info));
    assert_eq!(
        made.info.prop("width").unwrap().default,
        PropValue::Number(200.)
    );
    assert_eq!(made.info.prop("x").unwrap().default, PropValue::Number(0.));

    doc.add_types([made.info.clone()]);
    let undo = doc.apply_all(made.ops.clone()).unwrap();
    let instance = doc.item(made.instance).unwrap();
    assert_eq!(&*instance.type_name, "Header");
    assert_eq!(instance.name, "header");
    assert_eq!(instance.props.get("x"), Some(&PropValue::Number(20.)));
    assert_eq!(instance.props.get("y"), Some(&PropValue::Number(30.)));
    assert!(!instance.props.contains_key("width"));
    assert!(instance.children.is_empty());
    assert!(doc.find_by_name("title").is_none());
    // It stays where the item was, before the footer.
    let root = doc.item(doc.root()).unwrap();
    assert_eq!(root.children[0], made.instance);
    let text = doc.to_qml();
    assert!(
        text.contains("    Header {\n        id: header\n        x: 20\n        y: 30\n    }"),
        "{text}"
    );
    assert!(!text.contains("import \"\""));

    // Undo brings the item back.
    doc.apply_all(undo.inverses.into_iter().rev()).unwrap();
    assert_eq!(doc, original);
}

#[test]
fn the_folder_components_are_types_of_its_files() {
    let dir = TempDir::new("folder");
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let header = doc.find_by_name("header").unwrap().id;
    let made = extract(&doc, header, "Header").unwrap();
    std::fs::write(file_of(&dir.0, "Header"), &made.text).unwrap();
    // A component that uses another one is read once that one is known.
    std::fs::write(
        dir.0.join("Banner.qml"),
        "import QtQuick\n\nHeader {\n    height: 80\n}\n",
    )
    .unwrap();
    // Files whose name is not a type are not components.
    std::fs::write(dir.0.join("main.qml"), "import QtQuick\n\nItem {}\n").unwrap();

    let types = project_types(&dir.0, &TypeRegistry::builtin(), Some("Screen01"));
    let header_type = types.get("Header").expect("Header is a type");
    assert_eq!(
        header_type.prop("width").unwrap().default,
        PropValue::Number(200.)
    );
    assert_eq!(
        header_type.prop("color").unwrap().default,
        PropValue::Color(scene::Rgba::from_hex("#2d9cdb").unwrap())
    );
    let banner = types.get("Banner").expect("Banner is a type");
    assert_eq!(
        banner.prop("height").unwrap().default,
        PropValue::Number(80.)
    );
    assert_eq!(
        banner.prop("width").unwrap().default,
        PropValue::Number(200.)
    );
    assert!(types.get("main").is_none());
    // A file does not see itself as a component.
    let own = project_types(&dir.0, &TypeRegistry::builtin(), Some("Header"));
    assert!(own.get("Header").is_none());

    // A file using the component reads it as an item, not as kept text.
    let user = "import QtQuick\n\nItem {\n    Header {\n        id: top\n        x: 5\n    }\n}\n";
    let loaded = SceneDocument::from_qml_with_types(user, Arc::new(types)).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let top = loaded.document.find_by_name("top").unwrap();
    assert_eq!(&*top.type_name, "Header");
    assert_eq!(loaded.document.to_qml(), user);
    // And a new name avoids the file already there.
    let footer = doc.find_by_name("footer").unwrap();
    let mut renamed = footer.clone();
    renamed.name = "header".into();
    assert_eq!(suggest_name(&renamed, doc.types(), Some(&dir.0)), "Header1");
}

#[test]
fn component_type_follows_the_root_type() {
    let file =
        SceneDocument::from_qml("import QtQuick\n\nText {\n    text: \"Hi\"\n    x: 50\n}\n")
            .unwrap()
            .document;
    let info = component_type("Label2", &file);
    assert_eq!(info.name, "Label2");
    assert!(!info.container);
    assert_eq!(
        info.prop("text").unwrap().default,
        PropValue::String("Hi".into())
    );
    // Placement is up to each instance.
    assert_eq!(info.prop("x").unwrap().default, PropValue::Number(0.));
}

#[test]
fn extraction_that_would_break_a_reference_is_refused() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let root = doc.root();
    let header = doc.find_by_name("header").unwrap().id;
    let title = doc.find_by_name("title").unwrap().id;
    let footer = doc.find_by_name("footer").unwrap().id;

    assert!(extract(&doc, root, "Screen").is_err());
    assert!(extract(&doc, header, "header")
        .unwrap_err()
        .contains("capital"));
    assert!(extract(&doc, header, "Rectangle")
        .unwrap_err()
        .contains("already"));

    // A state that changes an item inside.
    let mut with_state = doc.clone();
    let mut state = State::new("open");
    state
        .overrides
        .insert((title, "text".into()), PropValue::String("Open".into()));
    with_state
        .apply(scene::Op::AddState { state, index: 0 })
        .unwrap();
    assert!(extract(&with_state, header, "Header")
        .unwrap_err()
        .contains("open"));

    // A binding outside that reads an item inside.
    let mut reads_in = doc.clone();
    reads_in
        .apply(scene::Op::SetProp {
            id: footer,
            state: None,
            prop: "text".into(),
            value: Some(PropValue::Binding(scene::Expr::new("title.text"))),
        })
        .unwrap();
    assert!(extract(&reads_in, header, "Header")
        .unwrap_err()
        .contains("title"));

    // An item inside that reads something outside cannot stand alone.
    let mut reads_out = doc.clone();
    reads_out
        .apply(scene::Op::SetProp {
            id: title,
            state: None,
            prop: "text".into(),
            value: Some(PropValue::Binding(scene::Expr::new("footer.text"))),
        })
        .unwrap();
    assert!(extract(&reads_out, header, "Header")
        .unwrap_err()
        .contains("footer"));
}

#[test]
fn an_instance_is_as_big_as_its_component() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let header = doc.find_by_name("header").unwrap().id;
    let made = extract(&doc, header, "Header").unwrap();
    let mut doc = doc;
    doc.add_types([made.info]);
    doc.apply_all(made.ops).unwrap();
    let eval = scene::Evaluator::new(&doc, None);
    let rect = eval.geometry(made.instance);
    assert_eq!((rect.origin.x, rect.origin.y), (20., 30.));
    assert_eq!((rect.size.x, rect.size.y), (200., 40.));
}

/// A Qt Design Studio project: components live in the project's own module, listed in
/// its `qmldir` and imported by name, and `.ui.qml` forms are used without the `.ui`.
#[test]
fn components_of_an_imported_project_module_are_types() {
    let dir = TempDir::new("module");
    let root = &dir.0;
    std::fs::write(
        root.join("Demo.qmlproject"),
        "import QmlProject\n\nProject {}\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("Demo")).unwrap();
    std::fs::create_dir_all(root.join("DemoContent")).unwrap();
    std::fs::write(
        root.join("Demo/qmldir"),
        "module Demo\nsingleton Constants 1.0 Constants.qml\nCard 1.0 Card.ui.qml\ninternal Hidden Hidden.qml\n",
    )
    .unwrap();
    std::fs::write(
        root.join("Demo/Card.ui.qml"),
        "import QtQuick\n\nRectangle {\n    width: 220\n    height: 72\n    color: \"#2a323d\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("DemoContent/Banner.ui.qml"),
        "import QtQuick\n\nRectangle {\n    width: 300\n    height: 40\n}\n",
    )
    .unwrap();
    let screen = root.join("DemoContent/Screen01.ui.qml");
    std::fs::write(
        &screen,
        "import QtQuick\nimport Demo\n\nRectangle {\n    Card {}\n    Banner {}\n}\n",
    )
    .unwrap();

    let types = scene::components::file_types(&screen, &TypeRegistry::builtin());
    let card = types.get("Card").expect("the module's component is a type");
    assert!(is_component(card));
    assert_eq!(card.prop("width").unwrap().default, PropValue::Number(220.));
    assert!(
        types.get("Banner").is_some(),
        "a form beside the file is a type"
    );
    assert!(
        types.get("Screen01").is_none(),
        "a file is not a type of itself"
    );
    assert!(types.get("Hidden").is_none());
    assert!(
        types.get("Constants").is_none(),
        "singletons are not item types"
    );

    let content = root.join("DemoContent");
    assert_eq!(
        scene::components::locate(&content, "Card"),
        Some(root.join("Demo/Card.ui.qml"))
    );
    assert_eq!(
        scene::components::locate(&content, "Banner"),
        Some(content.join("Banner.ui.qml"))
    );

    // Without the import, the module's components are not offered.
    let other = root.join("DemoContent/Other.qml");
    std::fs::write(&other, "import QtQuick\n\nItem {}\n").unwrap();
    let types = scene::components::file_types(&other, &TypeRegistry::builtin());
    assert!(types.get("Card").is_none());
}

/// `property alias title: label.text` on a component's root is a property of its
/// instances, of the kind and value of the property it stands for.
#[test]
fn alias_properties_are_part_of_a_component() {
    let text = "import QtQuick\n\nRectangle {\n    id: card\n    width: 220\n    height: 72\n    property alias roomName: nameText.text\n    property alias nameSize: nameText.font.pixelSize\n    property alias inner: nameText\n\n    Text {\n        id: nameText\n        text: qsTr(\"Living room\")\n        font.pixelSize: 16\n    }\n}\n";
    let file = SceneDocument::from_qml(text).unwrap().document;
    let info = component_type("RoomCard", &file);
    let room = info.prop("roomName").expect("the alias is a property");
    assert_eq!(room.kind, scene::PropKind::String);
    assert_eq!(room.default, PropValue::String("Living room".into()));
    let size = info.prop("nameSize").expect("a grouped property alias");
    assert_eq!(size.default, PropValue::Int(16));
    assert!(
        info.prop("inner").is_none(),
        "an alias of a whole item is left out"
    );

    let label = file.find_by_name("nameText").unwrap().id;
    assert_eq!(
        scene::components::alias_target(&file, "roomName"),
        Some((label, "text".to_string()))
    );
}

/// A screen sized by the project's `Constants` singleton, as in Qt Design Studio's
/// template, gives its instances (in `App.qml`) that size.
#[test]
fn a_component_sized_by_a_singleton_has_that_size() {
    let dir = TempDir::new("singleton");
    let root = &dir.0;
    std::fs::write(
        root.join("Demo.qmlproject"),
        "import QmlProject\n\nProject {}\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("Demo")).unwrap();
    std::fs::create_dir_all(root.join("DemoContent")).unwrap();
    std::fs::write(
        root.join("Demo/qmldir"),
        "module Demo\nsingleton Constants 1.0 Constants.qml\n",
    )
    .unwrap();
    std::fs::write(
        root.join("Demo/Constants.qml"),
        "pragma Singleton\nimport QtQuick\n\nQtObject {\n    readonly property int width: 1920\n    readonly property int height: 1080\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("DemoContent/Screen01.ui.qml"),
        "import QtQuick\nimport Demo\n\nRectangle {\n    width: Constants.width\n    height: Constants.height\n}\n",
    )
    .unwrap();
    let app = root.join("DemoContent/App.qml");
    std::fs::write(
        &app,
        "import QtQuick\nimport Demo\n\nWindow {\n    Screen01 {}\n}\n",
    )
    .unwrap();
    let types = scene::components::file_types(&app, &TypeRegistry::builtin());
    let screen = types.get("Screen01").unwrap();
    assert_eq!(
        screen.prop("width").unwrap().default,
        PropValue::Number(1920.)
    );
    assert_eq!(
        screen.prop("height").unwrap().default,
        PropValue::Number(1080.)
    );
}

/// Inline components (`component Badge: Rectangle { ... }`) are types of their file, and
/// a Loader's `sourceComponent` object is kept as a document of its own.
#[test]
fn inline_components_and_loaders() {
    let text = r##"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    component Badge: Rectangle {
        property alias label: badgeText.text
        width: 60
        height: 24
        color: "#ff9800"
        Text {
            id: badgeText
        }
    }

    Badge {
        id: badge
        label: "NEW"
    }

    Loader {
        id: loader
        width: 160
        height: 90
        sourceComponent: Badge {
            label: "Loaded"
        }
    }
}
"##;
    let doc = SceneDocument::from_qml(text).unwrap().document;
    assert_eq!(doc.to_qml(), text);
    let badge = doc.find_by_name("badge").unwrap();
    assert_eq!(badge.type_name, "Badge");
    let info = doc.types().get("Badge").unwrap();
    assert!(is_component(info));
    assert!(info.prop("label").is_some());
    let eval = scene::Evaluator::new(&doc, None);
    let size = eval.geometry(badge.id).size;
    assert_eq!((size.x, size.y), (60., 24.));
    let inline = doc.inline_component("Badge").unwrap();
    assert!(inline.find_by_name("badgeText").is_some());

    let loader = doc.find_by_name("loader").unwrap().id;
    let loaded = doc.delegate_document(loader).expect("the loaded object");
    let root = loaded.item(loaded.root()).unwrap();
    assert_eq!(root.type_name, "Badge");
    assert!(loaded.inline_component("Badge").is_some());
}

/// A CMake project's module has no qmldir until it is built: its `qt_add_qml_module`
/// `URI` names it, and its folder's files are its components.
#[test]
fn cmake_modules_are_found_by_their_uri() {
    let dir = std::env::temp_dir().join(format!("cmake-module-{}", std::process::id()));
    let content = dir.join("content");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::write(dir.join("App.qmlproject"), "import QmlProject\nProject {}\n").unwrap();
    std::fs::write(
        content.join("CMakeLists.txt"),
        "qt6_add_qml_module(app_content\n    URI \"content\"\n    QML_FILES\n        App.qml\n)\n",
    )
    .unwrap();
    std::fs::write(content.join("App.qml"), "import QtQuick\n\nRectangle {\n    width: 300\n    height: 200\n}\n").unwrap();
    std::fs::write(content.join("CardForm.ui.qml"), "import QtQuick\n\nItem {\n}\n").unwrap();
    let main = dir.join("Main.qml");
    let text = "import QtQuick\nimport content\n\nApp {\n}\n";
    std::fs::write(&main, text).unwrap();
    assert_eq!(
        scene::components::cmake_module_uri("qt_add_qml_module(x URI my.module VERSION 1.0)").as_deref(),
        Some("my.module")
    );
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    assert!(types.get("CardForm").is_some());
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    assert_eq!(doc.item(doc.root()).unwrap().type_name, "App");
    assert_eq!(doc.to_qml(), text);
    std::fs::remove_dir_all(&dir).ok();
}

/// Singletons' enums read as numbers, properties may read ones declared after them, and
/// one singleton may read another.
#[test]
fn singletons_read_enums_later_properties_and_each_other() {
    let dir = std::env::temp_dir().join(format!("singletons-{}", std::process::id()));
    let module = dir.join("App");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(dir.join("App.qmlproject"), "import QmlProject\nProject {}\n").unwrap();
    std::fs::write(
        module.join("qmldir"),
        "module App\nsingleton Constants 1.0 Constants.qml\nsingleton Settings 1.0 Settings.qml\n",
    )
    .unwrap();
    std::fs::write(
        module.join("Constants.qml"),
        "pragma Singleton\nimport QtQuick\n\nQtObject {\n    property bool isMobile: layout === Constants.Layout.Mobile\n    property bool isDesktop: layout === Constants.Layout.Desktop\n    enum Layout { Desktop, SmallDesktop, Mobile = 5 }\n    property int layout: Constants.Layout.Desktop\n    readonly property color accent: Settings.dark ? \"#002125\" : \"#ffffff\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        module.join("Settings.qml"),
        "pragma Singleton\nimport QtQuick\n\nQtObject {\n    property bool dark: false\n}\n",
    )
    .unwrap();
    let globals = scene::components::project_singletons(&dir);
    use scene::PropValue;
    assert_eq!(globals.get("Constants.Layout.Mobile"), Some(&PropValue::Int(5)));
    assert_eq!(globals.get("Constants.isMobile"), Some(&PropValue::Bool(false)));
    assert_eq!(globals.get("Constants.isDesktop"), Some(&PropValue::Bool(true)));
    assert_eq!(
        globals.get("Constants.accent"),
        Some(&PropValue::Color(scene::Rgba::rgb(0xffffff)))
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// `import "content"` makes a folder's files components, by its path from the file.
#[test]
fn directory_imports_find_a_folders_components() {
    let dir = std::env::temp_dir().join(format!("dir-import-{}", std::process::id()));
    let content = dir.join("content");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::write(
        content.join("Card.qml"),
        "import QtQuick\n\nRectangle {\n    width: 80\n    height: 40\n}\n",
    )
    .unwrap();
    let main = dir.join("main.qml");
    let text = "import QtQuick\nimport \"content\"\n\nItem {\n    width: 200\n    height: 100\n    Card {\n        id: card\n    }\n}\n";
    std::fs::write(&main, text).unwrap();
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    assert!(types.get("Card").is_some());
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    let card = doc.find_by_name("card").unwrap().id;
    let size = scene::Evaluator::new(&doc, None).geometry(card).size;
    assert_eq!((size.x, size.y), (80., 40.));
    assert_eq!(doc.to_qml(), text);
    std::fs::remove_dir_all(&dir).ok();
}

/// A file uses the components its own module lists (`content/Display.qml` in the qmldir
/// beside it) without an import; a CMake module's `QML_FILES` may sit in subfolders; a
/// module in a sibling folder of a CMake project is found; and a component whose root is
/// a `QtObject` is kept as code without a warning.
#[test]
fn own_module_sibling_modules_and_non_visual_components() {
    let dir = std::env::temp_dir().join(format!("own-module-{}", std::process::id()));
    let app = dir.join("App");
    let controls = dir.join("Controls");
    std::fs::create_dir_all(app.join("content")).unwrap();
    std::fs::create_dir_all(controls.join("parts")).unwrap();
    std::fs::write(dir.join("CMakeLists.txt"), "cmake_minimum_required(VERSION 3.16)\nproject(app LANGUAGES CXX)\n").unwrap();
    std::fs::write(
        app.join("qmldir"),
        "module App\nMain 1.0 Main.qml\nDisplay 1.0 content/Display.qml\nConfig 1.0 content/Config.qml\n",
    )
    .unwrap();
    std::fs::write(app.join("content/Display.qml"), "import QtQuick\n\nRectangle {\n    width: 50\n    height: 20\n}\n").unwrap();
    std::fs::write(app.join("content/Config.qml"), "import QtQml\n\nQtObject {\n    property int level: 1\n}\n").unwrap();
    std::fs::write(
        controls.join("CMakeLists.txt"),
        "qt_add_qml_module(controls\n    URI Controls\n    QML_FILES\n        parts/Knob.qml\n    RESOURCES\n        knob.png\n)\n",
    )
    .unwrap();
    std::fs::write(controls.join("parts/Knob.qml"), "import QtQuick\n\nItem {\n    width: 30\n    height: 30\n}\n").unwrap();
    let main = app.join("Main.qml");
    let text = "import QtQuick\nimport Controls\n\nItem {\n    width: 200\n    height: 100\n    Display {\n        id: display\n    }\n    Knob {\n        id: knob\n    }\n    Config {\n        id: config\n    }\n}\n";
    std::fs::write(&main, text).unwrap();
    assert_eq!(
        scene::components::cmake_qml_files("qt_add_qml_module(c URI C QML_FILES a/B.qml C.ui.qml RESOURCES x.png)"),
        vec!["a/B.qml".to_string(), "C.ui.qml".to_string()]
    );
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    assert!(types.get("Display").is_some());
    assert!(types.get("Knob").is_some());
    assert!(types.is_non_visual("Config"));
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    assert!(doc.find_by_name("display").is_some());
    assert!(doc.find_by_name("knob").is_some());
    assert_eq!(scene::diagnostics::check(&doc), vec![]);
    assert_eq!(doc.to_qml(), text);
    std::fs::remove_dir_all(&dir).ok();
}

/// A component's declared `implicitWidth` wins over its control's own size; an instance
/// is sized by running its component with the values it passes; and a component that
/// uses another component of the module reads after it, so its size counts it.
#[test]
fn instances_are_sized_by_the_values_they_pass() {
    let dir = std::env::temp_dir().join(format!("instance-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("App.qmlproject"), "import QmlProject\nProject {}\n").unwrap();
    // `Keys` sorts before `TallKey`, so it would read first without the ordering.
    std::fs::write(
        dir.join("TallKey.qml"),
        "import QtQuick\nimport QtQuick.Controls\n\nRoundButton {\n    implicitWidth: 38\n    implicitHeight: 38\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Keys.qml"),
        "import QtQuick\nimport QtQuick.Layouts\n\nItem {\n    id: pad\n    property bool wide: false\n    implicitWidth: wide ? row.width : 38\n    implicitHeight: row.height\n    RowLayout {\n        id: row\n        spacing: 0\n        TallKey {}\n        TallKey {}\n    }\n}\n",
    )
    .unwrap();
    let main = dir.join("Main.qml");
    let text = "import QtQuick\n\nItem {\n    width: 200\n    height: 100\n    Keys {\n        id: narrow\n    }\n    Keys {\n        id: wide\n        wide: true\n    }\n}\n";
    std::fs::write(&main, text).unwrap();
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    let eval = scene::Evaluator::new(&doc, None);
    let size = |name: &str| {
        let s = eval.geometry(doc.find_by_name(name).unwrap().id).size;
        (s.x, s.y)
    };
    assert_eq!(size("narrow"), (38., 38.));
    assert_eq!(size("wide"), (76., 38.));
    std::fs::remove_dir_all(&dir).ok();
}

/// An item sized by a child (`implicitHeight: grid.height`) gets the child's height:
/// working out the child's place does not read the item's own size.
#[test]
fn items_sized_by_a_child_get_its_size() {
    let text = "import QtQuick\nimport QtQuick.Layouts\n\nItem {\n    id: pad\n    implicitWidth: grid.width\n    implicitHeight: grid.height\n    GridLayout {\n        id: grid\n        columns: 2\n        Rectangle {\n            implicitWidth: 30\n            implicitHeight: 30\n        }\n        Rectangle {\n            implicitWidth: 30\n            implicitHeight: 30\n        }\n        Rectangle {\n            implicitWidth: 30\n            implicitHeight: 30\n        }\n    }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    let size = scene::Evaluator::new(&doc, None).geometry(doc.root()).size;
    assert_eq!((size.x, size.y), (65., 65.));
}

/// A component whose root is a popup is hidden until opened, like any popup: kept as
/// code where it is used, without a warning.
#[test]
fn popup_components_stay_as_text() {
    let dir = std::env::temp_dir().join(format!("popup-component-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("UrlPopup.qml"),
        "import QtQuick\nimport QtQuick.Controls\n\nPopup {\n    width: 200\n    height: 100\n}\n",
    )
    .unwrap();
    let main = dir.join("Main.qml");
    let text = "import QtQuick\n\nItem {\n    width: 300\n    height: 200\n    UrlPopup {\n        id: urlPopup\n    }\n}\n";
    std::fs::write(&main, text).unwrap();
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    assert!(types.get("UrlPopup").is_none());
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    assert!(doc.find_by_name("urlPopup").is_none());
    assert_eq!(scene::diagnostics::check(&doc), vec![]);
    assert_eq!(doc.to_qml(), text);
    std::fs::remove_dir_all(&dir).ok();
}

/// Lists in an anchored Column that are as wide as the Column, and one that reads its own
/// `y`, stack one under another: the Column's width comes from its anchors, and a
/// position read while the Column is placing its children is not kept.
#[test]
fn column_children_may_read_the_column_and_their_place() {
    let dir = std::env::temp_dir().join(format!("column-lists-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("TaskList.qml"),
        "import QtQuick\nimport QtQuick.Layouts\n\nColumn {\n    id: list\n    property int maxHeight: 400\n    spacing: 4\n    RowLayout {\n        width: list.width\n        height: 20\n    }\n}\n",
    )
    .unwrap();
    let main = dir.join("Lists.qml");
    let text = "import QtQuick\n\nItem {\n    width: 400\n    height: 600\n    Column {\n        id: column\n        anchors.fill: parent\n        spacing: 14\n        TaskList {\n            id: today\n            width: column.width\n            maxHeight: 180\n        }\n        TaskList {\n            id: week\n            width: column.width\n            maxHeight: column.height - y - 60\n        }\n        TaskList {\n            id: later\n            width: column.width\n            maxHeight: column.height - y\n        }\n    }\n}\n";
    std::fs::write(&main, text).unwrap();
    let types = scene::components::file_types(&main, &scene::TypeRegistry::builtin());
    let doc = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
        .unwrap()
        .document;
    let eval = scene::Evaluator::new(&doc, None);
    let rect = |name: &str| {
        let r = eval.geometry(doc.find_by_name(name).unwrap().id);
        (r.origin.y, r.size.x, r.size.y)
    };
    assert_eq!(rect("today"), (0., 400., 20.));
    assert_eq!(rect("week"), (34., 400., 20.));
    assert_eq!(rect("later"), (68., 400., 20.));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn component_objects_are_found_by_id() {
    let text = "import QtQuick\n\nItem {\n    Component {\n        id: card\n        Rectangle { width: 10; color: \"red\" }\n    }\n    Component { id: dot; Rectangle { width: 2 } }\n}\n";
    let doc = scene::SceneDocument::from_qml(text).unwrap().document;
    let found = doc.components();
    assert_eq!(found.len(), 2, "{found:?}");
    let card = doc.component_document("card").expect("card reads");
    let root = card.root();
    assert_eq!(card.item(root).unwrap().type_name, "Rectangle");
    assert!(doc.component_document("dot").is_some());
}
