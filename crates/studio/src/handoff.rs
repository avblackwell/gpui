//! Developer hand-off: CMake build files and C++ and Python entry points for a Qt Design
//! Studio project, so developers can open it in Qt Creator, build it, or run it with
//! PySide6. The layout follows what Qt Design Studio generates: a root `CMakeLists.txt`,
//! one QML module for `content` and one per module in `imports`, and `App/main.cpp`.
//! No GPUI dependency, so it is tested directly.

use std::path::{Path, PathBuf};

/// The `.qmlproject` file of the project `file` belongs to: the first one found in its
/// folder or a folder above it.
pub fn find_project(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(current) = dir {
        let found = std::fs::read_dir(current).ok().and_then(|entries| {
            let mut projects: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "qmlproject"))
                .collect();
            projects.sort();
            projects.into_iter().next()
        });
        if found.is_some() {
            return found;
        }
        dir = current.parent();
    }
    None
}

/// One generated file.
#[derive(Clone, Debug, PartialEq)]
pub struct Generated {
    /// Relative to the project folder, with `/` separators.
    pub path: String,
    pub text: String,
    /// Entry points are the developer's once written: they are not replaced.
    pub keep_existing: bool,
}

const QML_EXTENSIONS: &[&str] = &["qml", "js", "mjs"];
const RESOURCE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "svg", "webp", "gif", "bmp", "ttf", "otf", "json", "mesh", "ktx", "hdr",
    "wav", "mp3", "mp4", "frag", "vert", "qsb", "conf",
];

/// Files under `dir` with one of `extensions`, relative to `dir`, sorted, with `/`
/// separators. Hidden files and folders are skipped.
fn files_in(dir: &Path, extensions: &[&str]) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, extensions: &[&str], out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, extensions, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.contains(&e.to_ascii_lowercase().as_str()))
            {
                if let Ok(relative) = path.strip_prefix(root) {
                    let parts: Vec<String> = relative
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect();
                    out.push(parts.join("/"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, extensions, &mut out);
    out.sort();
    out
}

/// A CMake list, one quoted entry per line.
fn cmake_list(indent: &str, items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("{indent}\"{item}\"\n"))
        .collect()
}

/// A QML module in `imports`: its folder name, its URI (from its `qmldir`), and its
/// singletons.
#[derive(Clone, Debug, PartialEq)]
struct ImportModule {
    folder: String,
    uri: String,
    singletons: Vec<String>,
}

fn import_modules(project: &Path) -> Vec<ImportModule> {
    let imports = project.join("imports");
    let mut modules = Vec::new();
    for qmldir in find_qmldirs(&imports) {
        let path = imports.join(&qmldir);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let folder = qmldir.trim_end_matches("qmldir").trim_end_matches('/');
        let uri = text
            .lines()
            .find_map(|l| {
                l.trim()
                    .strip_prefix("module ")
                    .map(|m| m.trim().to_string())
            })
            .unwrap_or_else(|| folder.replace('/', "."));
        let singletons = text
            .lines()
            .filter_map(|l| {
                let mut words = l.split_whitespace();
                (words.next() == Some("singleton"))
                    .then(|| words.last().map(str::to_string))
                    .flatten()
            })
            .collect();
        modules.push(ImportModule {
            folder: folder.to_string(),
            uri,
            singletons,
        });
    }
    modules.sort_by(|a, b| a.folder.cmp(&b.folder));
    modules
}

fn find_qmldirs(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.file_name().is_some_and(|n| n == "qmldir") {
                if let Ok(relative) = path.strip_prefix(root) {
                    let parts: Vec<String> = relative
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect();
                    out.push(parts.join("/"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// A CMake target name for a module URI: `Demo.Helpers` gives `Demo_Helpers`.
fn target_name(uri: &str) -> String {
    uri.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// The `mainFile` of a `.qmlproject`, relative to the project folder.
pub fn main_file(project_file: &Path) -> String {
    std::fs::read_to_string(project_file)
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let rest = line.trim().strip_prefix("mainFile")?.trim_start();
                let value = rest.strip_prefix(':')?.trim().trim_matches('"');
                Some(value.to_string())
            })
        })
        .unwrap_or_else(|| "content/App.qml".into())
}

const MAIN_CPP: &str = r#"// The app's entry point. Generated once by the editor; yours to change.
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>

#include "import_qml_plugins.h"

int main(int argc, char *argv[])
{
    QGuiApplication app(argc, argv);
    QQuickStyle::setStyle("Basic");

    QQmlApplicationEngine engine;
    const QUrl url(u"qrc:/qt/qml/content/{main}"_qs);
    QObject::connect(
        &engine, &QQmlApplicationEngine::objectCreationFailed, &app,
        []() { QCoreApplication::exit(-1); }, Qt::QueuedConnection);
    engine.addImportPath(QCoreApplication::applicationDirPath() + "/qml");
    engine.addImportPath(":/");
    engine.load(url);

    if (engine.rootObjects().isEmpty())
        return -1;

    return app.exec();
}
"#;

const MAIN_PY: &str = r#"# Runs the project with PySide6: pip install PySide6, then python Python/main.py
# Generated once by the editor; yours to change.
import sys
from pathlib import Path

from PySide6.QtCore import QUrl
from PySide6.QtGui import QGuiApplication
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtQuickControls2 import QQuickStyle

PROJECT = Path(__file__).resolve().parent.parent


def main() -> int:
    app = QGuiApplication(sys.argv)
    QQuickStyle.setStyle("Basic")
    engine = QQmlApplicationEngine()
    engine.addImportPath(str(PROJECT / "imports"))
    engine.addImportPath(str(PROJECT))
    engine.load(QUrl.fromLocalFile(str(PROJECT / "{main}")))
    if not engine.rootObjects():
        return -1
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
"#;

/// The files that hand project `project_file` over to developers.
pub fn generate(project_file: &Path) -> Result<Vec<Generated>, String> {
    let project = project_file
        .parent()
        .ok_or("The project file has no folder.")?;
    let name = project_file
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("The project file has no name.")?;
    if !crate::templates::valid_name(name) {
        return Err(format!(
            "{name} cannot name a CMake project: use letters, digits and _."
        ));
    }
    let main = main_file(project_file);
    let main_in_content = main
        .strip_prefix("content/")
        .ok_or_else(|| format!("The main file {main} is not in the content folder."))?;
    let content = project.join("content");
    let qml = files_in(&content, QML_EXTENSIONS);
    if qml.is_empty() {
        return Err("The content folder has no QML files.".into());
    }
    let resources = files_in(&content, RESOURCE_EXTENSIONS);
    let modules = import_modules(project);
    let app = format!("{name}App");

    let mut out = Vec::new();
    let mut add = |path: &str, text: String, keep_existing: bool| {
        out.push(Generated {
            path: path.to_string(),
            text,
            keep_existing,
        })
    };

    let mut plugins: Vec<String> = vec!["contentplugin".into()];
    plugins.extend(
        modules
            .iter()
            .map(|m| format!("{}plugin", target_name(&m.uri))),
    );
    let subdirs: String = std::iter::once("content".to_string())
        .chain(modules.iter().map(|m| format!("imports/{}", m.folder)))
        .map(|dir| format!("add_subdirectory({dir})\n"))
        .collect();
    add(
        "CMakeLists.txt",
        format!(
            "# Generated by the editor's Generate Build Files. Regenerate after adding files.\n\
cmake_minimum_required(VERSION 3.21.1)\n\
\n\
project({app} LANGUAGES CXX)\n\
\n\
set(CMAKE_AUTOMOC ON)\n\
set(CMAKE_INCLUDE_CURRENT_DIR ON)\n\
\n\
find_package(Qt6 6.5 REQUIRED COMPONENTS Core Gui Qml Quick QuickControls2)\n\
qt_standard_project_setup(REQUIRES 6.5)\n\
\n\
qt_add_executable(${{CMAKE_PROJECT_NAME}}\n    App/main.cpp\n)\n\
\n\
{subdirs}\
\n\
target_link_libraries(${{CMAKE_PROJECT_NAME}} PRIVATE\n    Qt6::Core\n    Qt6::Gui\n    Qt6::Qml\n    Qt6::Quick\n    Qt6::QuickControls2\n{plugin_lines})\n\
\n\
set_target_properties(${{CMAKE_PROJECT_NAME}} PROPERTIES\n    WIN32_EXECUTABLE TRUE\n    MACOSX_BUNDLE TRUE\n)\n\
\n\
include(GNUInstallDirs)\n\
install(TARGETS ${{CMAKE_PROJECT_NAME}}\n    BUNDLE DESTINATION .\n    LIBRARY DESTINATION ${{CMAKE_INSTALL_LIBDIR}}\n    RUNTIME DESTINATION ${{CMAKE_INSTALL_BINDIR}}\n)\n",
            plugin_lines = plugins
                .iter()
                .map(|p| format!("    {p}\n"))
                .collect::<String>(),
        ),
        false,
    );

    let resource_block = if resources.is_empty() {
        String::new()
    } else {
        format!("    RESOURCES\n{}", cmake_list("        ", &resources))
    };
    add(
        "content/CMakeLists.txt",
        format!(
            "# Generated by the editor's Generate Build Files.\n\
qt_add_library(content STATIC)\n\
qt_add_qml_module(content\n    URI \"content\"\n    VERSION 1.0\n{resource_block}    QML_FILES\n{qml_files})\n",
            qml_files = cmake_list("        ", &qml),
        ),
        false,
    );

    for module in &modules {
        let dir = project.join("imports").join(&module.folder);
        let files = files_in(&dir, QML_EXTENSIONS);
        let target = target_name(&module.uri);
        let singletons: String = module
            .singletons
            .iter()
            .map(|file| {
                format!("set_source_files_properties(\"{file}\" PROPERTIES QT_QML_SINGLETON_TYPE TRUE)\n")
            })
            .collect();
        let module_resources = files_in(&dir, RESOURCE_EXTENSIONS);
        let module_resource_block = if module_resources.is_empty() {
            String::new()
        } else {
            format!(
                "    RESOURCES\n{}",
                cmake_list("        ", &module_resources)
            )
        };
        add(
            &format!("imports/{}/CMakeLists.txt", module.folder),
            format!(
                "# Generated by the editor's Generate Build Files.\n\
{singletons}\
qt_add_library({target} STATIC)\n\
qt_add_qml_module({target}\n    URI \"{uri}\"\n    VERSION 1.0\n{module_resource_block}    QML_FILES\n{files})\n",
                uri = module.uri,
                files = cmake_list("        ", &files),
            ),
            false,
        );
    }

    let imports: String = std::iter::once("contentPlugin".to_string())
        .chain(
            modules
                .iter()
                .map(|m| format!("{}Plugin", target_name(&m.uri))),
        )
        .map(|p| format!("Q_IMPORT_QML_PLUGIN({p})\n"))
        .collect();
    add(
        "App/import_qml_plugins.h",
        format!(
            "// Generated by the editor's Generate Build Files. The project's QML modules are\n\
// static libraries, linked into the app.\n\
#pragma once\n\
\n\
#include <QtQml/qqmlextensionplugin.h>\n\
\n\
{imports}"
        ),
        false,
    );
    add(
        "App/main.cpp",
        MAIN_CPP.replace("{main}", main_in_content),
        true,
    );
    add("Python/main.py", MAIN_PY.replace("{main}", &main), true);
    add(
        "Python/pyproject.toml",
        format!(
            "[project]\nname = \"{}\"\nversion = \"0.1.0\"\nrequires-python = \">=3.9\"\ndependencies = [\"PySide6>=6.5\"]\n\n[tool.pyside6-project]\nfiles = [\"main.py\"]\n",
            name.to_ascii_lowercase()
        ),
        true,
    );
    Ok(out)
}

/// What writing the hand-off files did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Written {
    pub written: Vec<String>,
    /// Entry points that were already there and were left alone.
    pub kept: Vec<String>,
}

impl Written {
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Generated {} build file{}: {}.",
            self.written.len(),
            if self.written.len() == 1 { "" } else { "s" },
            self.written.join(", ")
        );
        if !self.kept.is_empty() {
            text.push_str(&format!(" Kept your {}.", self.kept.join(", ")));
        }
        text
    }
}

/// Writes the hand-off files for `project_file`, replacing earlier build files but not
/// entry points the developer may have changed.
pub fn write(project_file: &Path) -> Result<Written, String> {
    let project = project_file
        .parent()
        .ok_or("The project file has no folder.")?;
    let mut result = Written::default();
    for file in generate(project_file)? {
        let path = project.join(&file.path);
        if file.keep_existing && path.exists() {
            result.kept.push(file.path);
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, &file.text).map_err(|e| format!("{}: {e}", file.path))?;
        result.written.push(file.path);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::{create_project, ProjectPreset, ProjectSpec};

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("studio-handoff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project(dir: &Path) -> PathBuf {
        let spec = ProjectSpec {
            name: "Demo".into(),
            location: dir.to_path_buf(),
            preset: ProjectPreset::Empty,
            style: crate::controls_paint::Style::Basic,
            qt_version: "6.8".into(),
            width: 640,
            height: 480,
        };
        let screen = create_project(&spec).unwrap();
        std::fs::write(screen.parent().unwrap().join("images/logo.png"), b"png").unwrap();
        dir.join("Demo/Demo.qmlproject")
    }

    #[test]
    fn a_project_gets_cmake_and_entry_points() {
        let dir = temp("generate");
        let project_file = project(&dir);
        let screen = dir.join("Demo/content/Screen01.ui.qml");
        assert_eq!(find_project(&screen), Some(project_file.clone()));
        assert_eq!(find_project(&dir.join("elsewhere.qml")), None);

        let files = generate(&project_file).unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "CMakeLists.txt",
                "content/CMakeLists.txt",
                "imports/Demo/CMakeLists.txt",
                "App/import_qml_plugins.h",
                "App/main.cpp",
                "Python/main.py",
                "Python/pyproject.toml",
            ]
        );
        let text = |path: &str| files.iter().find(|f| f.path == path).unwrap().text.clone();
        let root = text("CMakeLists.txt");
        assert!(root.contains("project(DemoApp LANGUAGES CXX)"));
        assert!(root.contains("add_subdirectory(content)\nadd_subdirectory(imports/Demo)\n"));
        assert!(root.contains("    contentplugin\n    Demoplugin\n"));
        let content = text("content/CMakeLists.txt");
        assert!(
            content.contains("    RESOURCES\n        \"images/logo.png\"\n"),
            "{content}"
        );
        assert!(
            content.contains("        \"App.qml\"\n        \"Screen01.ui.qml\"\n"),
            "{content}"
        );
        let module = text("imports/Demo/CMakeLists.txt");
        assert!(module.contains(
            "set_source_files_properties(\"Constants.qml\" PROPERTIES QT_QML_SINGLETON_TYPE TRUE)"
        ));
        assert!(module.contains("URI \"Demo\""));
        assert!(text("App/import_qml_plugins.h")
            .contains("Q_IMPORT_QML_PLUGIN(contentPlugin)\nQ_IMPORT_QML_PLUGIN(DemoPlugin)\n"));
        assert!(text("App/main.cpp").contains("qrc:/qt/qml/content/App.qml"));
        assert!(text("Python/main.py").contains("PROJECT / \"content/App.qml\""));
    }

    #[test]
    fn writing_again_keeps_the_entry_points() {
        let dir = temp("write");
        let project_file = project(&dir);
        let first = write(&project_file).unwrap();
        assert_eq!(first.written.len(), 7);
        assert!(first.kept.is_empty());

        let main = dir.join("Demo/App/main.cpp");
        std::fs::write(&main, "// mine\n").unwrap();
        std::fs::write(
            dir.join("Demo/content/Screen02.qml"),
            "import QtQuick\nItem {}\n",
        )
        .unwrap();
        let second = write(&project_file).unwrap();
        assert_eq!(
            second.kept,
            ["App/main.cpp", "Python/main.py", "Python/pyproject.toml"]
        );
        assert_eq!(std::fs::read_to_string(&main).unwrap(), "// mine\n");
        let content = std::fs::read_to_string(dir.join("Demo/content/CMakeLists.txt")).unwrap();
        assert!(content.contains("\"Screen02.qml\""), "new files are listed");
        assert!(second.summary().contains("Kept your App/main.cpp"));
    }

    #[test]
    fn a_project_without_content_is_refused() {
        let dir = temp("empty");
        let file = dir.join("Empty.qmlproject");
        std::fs::write(
            &file,
            "import QmlProject\nProject {\n    mainFile: \"content/App.qml\"\n}\n",
        )
        .unwrap();
        assert!(generate(&file).unwrap_err().contains("no QML files"));
        let odd = dir.join("Odd.qmlproject");
        std::fs::write(&odd, "Project {\n    mainFile: \"App.qml\"\n}\n").unwrap();
        assert!(generate(&odd)
            .unwrap_err()
            .contains("not in the content folder"));
    }

    #[gpui::test]
    fn the_file_menu_writes_them_for_the_open_project(cx: &mut gpui::TestAppContext) {
        use crate::workspace::Workspace;
        let dir = temp("menu");
        let project_file = project(&dir);
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let output = workspace.read_with(cx, |w, _| w.output().clone());

        // An untitled file is in no project.
        workspace.update(cx, |w, cx| w.generate_build_files(cx));
        output.read_with(cx, |log, _| assert!(log.lines().back().unwrap().error));

        cx.update(|_, cx| crate::files::open_path(document.clone(), project_file.clone(), cx))
            .detach();
        cx.run_until_parked();
        workspace.update(cx, |w, cx| w.generate_build_files(cx));
        assert!(dir.join("Demo/CMakeLists.txt").exists());
        assert!(dir.join("Demo/Python/main.py").exists());
        output.read_with(cx, |log, _| {
            let last = log.lines().back().unwrap();
            assert!(!last.error);
            assert!(
                last.text.starts_with("Generated 7 build files"),
                "{}",
                last.text
            );
        });
    }
}
