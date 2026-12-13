//! What New Project and New File create: project presets with Qt Design Studio's folder
//! layout, and file templates. Pure functions plus the code that writes them to disk.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::controls_paint::Style;

/// The Qt versions New Project targets, newest first: written as the project's
/// `quickVersion`.
pub const QT_VERSIONS: [&str; 5] = ["6.8", "6.7", "6.6", "6.5", "6.4"];

/// A starting point for a new project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectPreset {
    Empty,
    Scroll,
    Stack,
    Swipe,
    Launcher,
}

impl ProjectPreset {
    pub const ALL: [ProjectPreset; 5] = [
        ProjectPreset::Empty,
        ProjectPreset::Scroll,
        ProjectPreset::Stack,
        ProjectPreset::Swipe,
        ProjectPreset::Launcher,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ProjectPreset::Empty => "Empty",
            ProjectPreset::Scroll => "Scroll (mobile)",
            ProjectPreset::Stack => "Stack (mobile)",
            ProjectPreset::Swipe => "Swipe (mobile)",
            ProjectPreset::Launcher => "Launcher (desktop)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ProjectPreset::Empty => "One screen with a button and a label.",
            ProjectPreset::Scroll => "A column of cards that scrolls vertically.",
            ProjectPreset::Stack => "Pages pushed onto a stack, with a header bar.",
            ProjectPreset::Swipe => "Pages side by side with a page indicator.",
            ProjectPreset::Launcher => "A desktop launcher with a sidebar and tiles.",
        }
    }

    /// The screen size it starts with.
    pub fn size(self) -> (u32, u32) {
        match self {
            ProjectPreset::Empty | ProjectPreset::Launcher => (1920, 1080),
            _ => (1080, 1920),
        }
    }
}

/// What New Project asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectSpec {
    pub name: String,
    /// The folder the project folder goes in.
    pub location: PathBuf,
    pub width: u32,
    pub height: u32,
    pub preset: ProjectPreset,
    /// The Qt Quick Controls style, written to `qtquickcontrols2.conf`.
    pub style: Style,
    /// One of [`QT_VERSIONS`].
    pub qt_version: String,
}

/// New Project settings saved under a name of the user's, listed after the built-in
/// presets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomPreset {
    pub name: String,
    pub base: ProjectPreset,
    pub width: u32,
    pub height: u32,
    pub style: String,
    pub qt_version: String,
}

/// Where custom presets are kept: next to the saved workspaces.
pub fn custom_presets_path() -> Option<PathBuf> {
    crate::dock::workspaces::default_path().map(|p| p.with_file_name("presets.json"))
}

/// The custom presets in `file`, or none if it is missing or unreadable.
pub fn load_custom_presets(file: &Path) -> Vec<CustomPreset> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Adds `preset` to `file`, replacing one of the same name, and returns the new list.
pub fn save_custom_preset(file: &Path, preset: CustomPreset) -> Result<Vec<CustomPreset>, String> {
    if preset.name.trim().is_empty() {
        return Err("Name the preset first.".into());
    }
    let mut presets = load_custom_presets(file);
    presets.retain(|p| p.name != preset.name);
    presets.push(preset);
    write_custom_presets(file, &presets)?;
    Ok(presets)
}

/// Removes the preset named `name` from `file`, and returns the new list.
pub fn delete_custom_preset(file: &Path, name: &str) -> Result<Vec<CustomPreset>, String> {
    let mut presets = load_custom_presets(file);
    presets.retain(|p| p.name != name);
    write_custom_presets(file, &presets)?;
    Ok(presets)
}

fn write_custom_presets(file: &Path, presets: &[CustomPreset]) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(presets).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| format!("Could not save the preset: {e}"))
}

/// Whether `name` can name a project or file: a letter, then letters, digits or `_`.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The screen every project starts on, relative to the project folder.
pub const MAIN_UI_FILE: &str = "content/Screen01.ui.qml";

/// The files of a new project, relative to its folder.
pub fn project_files(spec: &ProjectSpec) -> Vec<(PathBuf, String)> {
    let name = &spec.name;
    let (w, h) = (spec.width, spec.height);
    vec![
        (
            format!("{name}.qmlproject").into(),
            format!(
                "import QmlProject\n\nProject {{\n    mainFile: \"content/App.qml\"\n    mainUiFile: \"{MAIN_UI_FILE}\"\n\n    QmlFiles {{\n        directory: \"content\"\n    }}\n\n    QmlFiles {{\n        directory: \"imports\"\n    }}\n\n    ImageFiles {{\n        directory: \"content\"\n    }}\n\n    FontFiles {{\n        directory: \"fonts\"\n    }}\n\n    importPaths: [ \"imports\", \".\" ]\n    fileSelectors: [ \"WindowSize\" ]\n    qt6Project: true\n    qdsVersion: \"4.7\"\n    quickVersion: \"{qt}\"\n\n    Files {{\n        filter: \"qtquickcontrols2.conf\"\n    }}\n\n    Environment {{\n        QT_QUICK_CONTROLS_CONF: \"qtquickcontrols2.conf\"\n    }}\n}}\n",
                qt = spec.qt_version
            ),
        ),
        (
            crate::controls_paint::CONF_FILE.into(),
            format!("[Controls]\nStyle={}\n", spec.style.name()),
        ),
        (
            "content/App.qml".into(),
            format!(
                "import QtQuick\nimport {name}\n\nWindow {{\n    width: Constants.width\n    height: Constants.height\n    visible: true\n    title: \"{name}\"\n\n    Screen01 {{\n        id: mainScreen\n    }}\n}}\n"
            ),
        ),
        (MAIN_UI_FILE.into(), screen(spec.preset, w, h)),
        (
            format!("imports/{name}/Constants.qml").into(),
            format!(
                "pragma Singleton\nimport QtQuick\n\nQtObject {{\n    readonly property int width: {w}\n    readonly property int height: {h}\n\n    readonly property color backgroundColor: \"#eaeaea\"\n    readonly property font font: Qt.font({{\n        family: Qt.application.font.family,\n        pixelSize: Qt.application.font.pixelSize\n    }})\n    readonly property font largeFont: Qt.font({{\n        family: Qt.application.font.family,\n        pixelSize: Qt.application.font.pixelSize * 1.6\n    }})\n}}\n"
            ),
        ),
        (
            format!("imports/{name}/qmldir").into(),
            format!("module {name}\nsingleton Constants 1.0 Constants.qml\n"),
        ),
        ("content/images/.keep".into(), String::new()),
        ("fonts/.keep".into(), String::new()),
    ]
}

/// The first screen of a preset. Sizes are written out, so the screen shows at its size
/// in the editor; `Constants` holds the same values for the running app.
fn screen(preset: ProjectPreset, w: u32, h: u32) -> String {
    let body = match preset {
        ProjectPreset::Empty => format!(
            "    Button {{\n        id: button\n        x: {}\n        y: {}\n        width: 200\n        height: 60\n        text: qsTr(\"Press me\")\n    }}\n\n    Text {{\n        id: label\n        x: {}\n        y: {}\n        width: 400\n        height: 40\n        text: qsTr(\"Hello {{}}\")\n        font.pixelSize: 32\n        horizontalAlignment: Text.AlignHCenter\n    }}\n",
            w / 2 - 100,
            h / 2 + 20,
            w / 2 - 200,
            h / 2 - 80,
        ),
        ProjectPreset::Scroll => {
            let mut cards = String::new();
            for i in 1..=6 {
                cards.push_str(&format!(
                    "\n            Rectangle {{\n                id: card{i}\n                width: {}\n                height: 360\n                radius: 24\n                color: \"#ffffff\"\n            }}\n",
                    w - 96
                ));
            }
            format!(
                "    ScrollView {{\n        id: scrollView\n        x: 0\n        y: 0\n        width: {w}\n        height: {h}\n\n        Column {{\n            id: column\n            x: 48\n            y: 48\n            spacing: 32\n{cards}        }}\n    }}\n"
            )
        }
        ProjectPreset::Stack => format!(
            "    ToolBar {{\n        id: header\n        x: 0\n        y: 0\n        width: {w}\n        height: 140\n\n        Label {{\n            id: headerLabel\n            x: 48\n            y: 40\n            text: qsTr(\"Home\")\n            font.pixelSize: 48\n        }}\n    }}\n\n    StackView {{\n        id: stackView\n        x: 0\n        y: 140\n        width: {w}\n        height: {}\n    }}\n",
            h - 140
        ),
        ProjectPreset::Swipe => format!(
            "    SwipeView {{\n        id: swipeView\n        x: 0\n        y: 0\n        width: {w}\n        height: {}\n\n        Page {{\n            id: page1\n        }}\n\n        Page {{\n            id: page2\n        }}\n\n        Page {{\n            id: page3\n        }}\n    }}\n\n    PageIndicator {{\n        id: indicator\n        x: {}\n        y: {}\n        count: 3\n    }}\n",
            h - 120,
            w / 2 - 40,
            h - 80
        ),
        ProjectPreset::Launcher => {
            let mut tiles = String::new();
            for i in 0..6u32 {
                tiles.push_str(&format!(
                    "\n    Rectangle {{\n        id: tile{}\n        x: {}\n        y: {}\n        width: 420\n        height: 300\n        radius: 16\n        color: \"#ffffff\"\n    }}\n",
                    i + 1,
                    400 + (i % 3) * 460,
                    120 + (i / 3) * 340
                ));
            }
            format!(
                "    Rectangle {{\n        id: sidebar\n        x: 0\n        y: 0\n        width: 320\n        height: {h}\n        color: \"#2b2f36\"\n    }}\n{tiles}"
            )
        }
    };
    format!(
        "import QtQuick\nimport QtQuick.Controls\n\nRectangle {{\n    id: rectangle\n    width: {w}\n    height: {h}\n    color: \"#eaeaea\"\n\n{body}}}\n"
    )
}

/// Writes a new project and returns the path of its first screen. Refuses a folder that
/// already exists, so nothing is overwritten.
pub fn create_project(spec: &ProjectSpec) -> Result<PathBuf, String> {
    if !valid_name(&spec.name) {
        return Err(format!(
            "\"{}\" is not a valid project name: start with a letter and use letters, digits or _",
            spec.name
        ));
    }
    if spec.width == 0 || spec.height == 0 {
        return Err("The screen size must be larger than 0".into());
    }
    let folder = spec.location.join(&spec.name);
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    for (relative, text) in project_files(spec) {
        let path = folder.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(folder.join(MAIN_UI_FILE))
}

/// The file a `.qmlproject` opens on: its `mainUiFile`, else its `mainFile`.
pub fn project_main_file(project: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(project).ok()?;
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let rest = line
                .trim()
                .strip_prefix(key)?
                .trim_start()
                .strip_prefix(':')?;
            Some(rest.trim().trim_matches('"').to_string())
        })
    };
    let relative = value("mainUiFile").or_else(|| value("mainFile"))?;
    Some(project.parent()?.join(relative))
}

/// A file New File can create.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTemplate {
    QtQuickFile,
    UiForm,
    CustomButton,
    CustomCheckBox,
    CustomSwitch,
    CustomSlider,
    CustomSpinBox,
    CustomDial,
    ListModel,
    JavaScript,
    PlaceholderData,
    DataSingleton,
}

impl FileTemplate {
    pub const ALL: [FileTemplate; 12] = [
        FileTemplate::QtQuickFile,
        FileTemplate::UiForm,
        FileTemplate::CustomButton,
        FileTemplate::CustomCheckBox,
        FileTemplate::CustomSwitch,
        FileTemplate::CustomSlider,
        FileTemplate::CustomSpinBox,
        FileTemplate::CustomDial,
        FileTemplate::ListModel,
        FileTemplate::JavaScript,
        FileTemplate::PlaceholderData,
        FileTemplate::DataSingleton,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FileTemplate::QtQuickFile => "Qt Quick File",
            FileTemplate::UiForm => "Qt Quick UI Form",
            FileTemplate::CustomButton => "Custom Button",
            FileTemplate::CustomCheckBox => "Custom Check Box",
            FileTemplate::CustomSwitch => "Custom Switch",
            FileTemplate::CustomSlider => "Custom Slider",
            FileTemplate::CustomSpinBox => "Custom Spin Box",
            FileTemplate::CustomDial => "Custom Dial",
            FileTemplate::ListModel => "List Model",
            FileTemplate::JavaScript => "JavaScript File",
            FileTemplate::PlaceholderData => "Placeholder Data",
            FileTemplate::DataSingleton => "Data Singleton",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            FileTemplate::QtQuickFile => "A component with an Item as its root.",
            FileTemplate::UiForm => "A .ui.qml form: design only, no logic.",
            FileTemplate::CustomButton => {
                "A button made of a rectangle, a label and a pressed state."
            }
            FileTemplate::CustomCheckBox => {
                "A check box with a checked property, a label and an unchecked state."
            }
            FileTemplate::CustomSwitch => "A switch with a checked property and an off state.",
            FileTemplate::CustomSlider => {
                "A slider with a value from 0 to 1, a draggable handle and a pressed state."
            }
            FileTemplate::CustomSpinBox => {
                "A spin box with value, from and to, and − and + buttons."
            }
            FileTemplate::CustomDial => "A dial with a value from 0 to 1 that turns as you drag.",
            FileTemplate::ListModel => "A ListModel with a few elements.",
            FileTemplate::JavaScript => "A JavaScript library for logic and data.",
            FileTemplate::PlaceholderData => {
                "A list model in dummydata/: a view whose model has this name shows it."
            }
            FileTemplate::DataSingleton => {
                "A QML singleton of sample values, listed in qmldir: bind to Name.value."
            }
        }
    }

    pub fn file_name(self, name: &str) -> String {
        match self {
            FileTemplate::UiForm => format!("{name}.ui.qml"),
            FileTemplate::JavaScript => format!("{name}.js"),
            _ => format!("{name}.qml"),
        }
    }

    pub fn default_name(self) -> &'static str {
        match self {
            FileTemplate::QtQuickFile => "MyComponent",
            FileTemplate::UiForm => "Screen02",
            FileTemplate::CustomButton => "CustomButton",
            FileTemplate::CustomCheckBox => "CustomCheckBox",
            FileTemplate::CustomSwitch => "CustomSwitch",
            FileTemplate::CustomSlider => "CustomSlider",
            FileTemplate::CustomSpinBox => "CustomSpinBox",
            FileTemplate::CustomDial => "CustomDial",
            FileTemplate::ListModel => "MyListModel",
            FileTemplate::JavaScript => "logic",
            FileTemplate::PlaceholderData => "dataModel",
            FileTemplate::DataSingleton => "SimulatedData",
        }
    }

    /// Whether the editor opens the file once created.
    pub fn opens(self) -> bool {
        !matches!(self, FileTemplate::JavaScript | FileTemplate::DataSingleton)
    }

    pub fn contents(self, name: &str) -> String {
        match self {
            FileTemplate::QtQuickFile => {
                "import QtQuick\n\nItem {\n    id: root\n    width: 200\n    height: 200\n}\n"
                    .into()
            }
            FileTemplate::UiForm => "import QtQuick\nimport QtQuick.Controls\n\nRectangle {\n    id: root\n    width: 1080\n    height: 1920\n    color: \"#eaeaea\"\n}\n".into(),
            FileTemplate::CustomButton => "import QtQuick\n\nRectangle {\n    id: control\n    width: 160\n    height: 48\n    color: \"#00000000\"\n    radius: 4\n    border.width: 1\n    border.color: \"#047eff\"\n\n    Text {\n        id: label\n        x: 0\n        y: 0\n        width: 160\n        height: 48\n        color: \"#047eff\"\n        text: qsTr(\"Button\")\n        font.pixelSize: 16\n        horizontalAlignment: Text.AlignHCenter\n        verticalAlignment: Text.AlignVCenter\n    }\n\n    MouseArea {\n        id: mouseArea\n        x: 0\n        y: 0\n        width: 160\n        height: 48\n    }\n\n    states: [\n        State {\n            name: \"pressed\"\n            when: mouseArea.pressed\n            PropertyChanges {\n                target: control\n                color: \"#047eff\"\n            }\n            PropertyChanges {\n                target: label\n                color: \"#ffffff\"\n            }\n        }\n    ]\n}\n".into(),
            FileTemplate::CustomCheckBox => include_str!("control_templates/CustomCheckBox.qml").into(),
            FileTemplate::CustomSwitch => include_str!("control_templates/CustomSwitch.qml").into(),
            FileTemplate::CustomSlider => include_str!("control_templates/CustomSlider.qml").into(),
            FileTemplate::CustomSpinBox => include_str!("control_templates/CustomSpinBox.qml").into(),
            FileTemplate::CustomDial => include_str!("control_templates/CustomDial.qml").into(),
            FileTemplate::DataSingleton => "pragma Singleton\nimport QtQuick\n\nQtObject {\n    property real value: 42\n    property string label: \"Sample\"\n    property bool active: true\n}\n".into(),
            FileTemplate::ListModel | FileTemplate::PlaceholderData => "import QtQuick\n\nListModel {\n    ListElement {\n        name: \"Red\"\n        colorCode: \"red\"\n    }\n    ListElement {\n        name: \"Green\"\n        colorCode: \"green\"\n    }\n    ListElement {\n        name: \"Blue\"\n        colorCode: \"blue\"\n    }\n}\n".into(),
            FileTemplate::JavaScript => format!(
                "// {name}.js\n.pragma library\n\nfunction clamp(value, low, high) {{\n    return Math.max(low, Math.min(high, value))\n}}\n"
            ),
        }
    }
}

/// Writes a new file from `template` in `folder` and returns its path. Refuses to
/// overwrite a file.
pub fn create_file(template: FileTemplate, name: &str, folder: &Path) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err(format!(
            "\"{name}\" is not a valid file name: start with a letter and use letters, digits or _"
        ));
    }
    // Placeholder data lives in the `dummydata` folder beside the files that use it.
    let folder = if template == FileTemplate::PlaceholderData {
        folder.join(crate::placeholder::DUMMY_FOLDER)
    } else {
        folder.to_path_buf()
    };
    let path = folder.join(template.file_name(name));
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::write(&path, template.contents(name)).map_err(|e| e.to_string())?;
    // A singleton is only one once its folder's qmldir says so.
    if template == FileTemplate::DataSingleton {
        let qmldir = folder.join("qmldir");
        let mut text = std::fs::read_to_string(&qmldir).unwrap_or_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!(
            "singleton {name} 1.0 {}\n",
            template.file_name(name)
        ));
        std::fs::write(&qmldir, text).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

/// Where New File puts files: the project's `content` folder when it has one, else the
/// current file's folder.
pub fn new_file_folder(current: Option<&Path>) -> Option<PathBuf> {
    let file = current?;
    let root = crate::panels::files::project_root(file)?;
    let content = root.join("content");
    if crate::panels::files::project_file(&root).is_some() && content.is_dir() {
        return Some(content);
    }
    file.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::SceneDocument;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("studio-tpl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_preset_screen_loads_cleanly() {
        for preset in ProjectPreset::ALL {
            let (w, h) = preset.size();
            let text = screen(preset, w, h);
            let loaded = SceneDocument::from_qml(&text)
                .unwrap_or_else(|e| panic!("{preset:?}: {e}\n{text}"));
            assert!(
                loaded.warnings.is_empty(),
                "{preset:?}: {:?}",
                loaded.warnings
            );
            // Unchanged files are written back as they were, and have no issues.
            assert_eq!(loaded.document.to_qml(), text, "{preset:?}");
            assert_eq!(
                scene::diagnostics::check(&loaded.document),
                vec![],
                "{preset:?}"
            );
        }
    }

    #[test]
    fn qml_templates_load_cleanly() {
        for template in FileTemplate::ALL.into_iter().filter(|t| t.opens()) {
            if template == FileTemplate::ListModel {
                continue;
            }
            let text = template.contents("Thing");
            let loaded = SceneDocument::from_qml(&text)
                .unwrap_or_else(|e| panic!("{template:?}: {e}\n{text}"));
            assert!(
                loaded.warnings.is_empty(),
                "{template:?}: {:?}",
                loaded.warnings
            );
            assert_eq!(loaded.document.to_qml(), text, "{template:?}");
            assert_eq!(
                scene::diagnostics::check(&loaded.document),
                vec![],
                "{template:?}"
            );
        }
    }

    #[test]
    fn projects_are_written_with_their_structure_and_never_overwritten() {
        let dir = temp("project");
        let spec = ProjectSpec {
            name: "Demo".into(),
            location: dir.clone(),
            width: 800,
            height: 600,
            preset: ProjectPreset::Empty,
            style: crate::controls_paint::Style::Basic,
            qt_version: "6.8".into(),
        };
        let main = create_project(&spec).unwrap();
        assert_eq!(main, dir.join("Demo/content/Screen01.ui.qml"));
        for file in [
            "Demo.qmlproject",
            "content/App.qml",
            "imports/Demo/Constants.qml",
            "imports/Demo/qmldir",
        ] {
            assert!(dir.join("Demo").join(file).is_file(), "{file}");
        }
        assert!(
            std::fs::read_to_string(dir.join("Demo/imports/Demo/Constants.qml"))
                .unwrap()
                .contains("readonly property int width: 800")
        );
        assert_eq!(
            project_main_file(&dir.join("Demo/Demo.qmlproject")),
            Some(dir.join("Demo/content/Screen01.ui.qml"))
        );
        assert_eq!(new_file_folder(Some(&main)), Some(dir.join("Demo/content")));
        assert!(create_project(&spec)
            .unwrap_err()
            .contains("already exists"));
        let bad = ProjectSpec {
            name: "2fast".into(),
            ..spec
        };
        assert!(create_project(&bad).is_err());

        let file =
            create_file(FileTemplate::UiForm, "Screen02", &dir.join("Demo/content")).unwrap();
        assert_eq!(file, dir.join("Demo/content/Screen02.ui.qml"));
        assert!(create_file(FileTemplate::UiForm, "Screen02", &dir.join("Demo/content")).is_err());
        assert!(create_file(FileTemplate::JavaScript, "my-lib", &dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
