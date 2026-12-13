//! Placeholder and simulated data for the open file, published to the canvas: list
//! models and objects in the `dummydata` folder (a view whose `model` names one shows its
//! elements), the root's stand-in parent from `dummydata/context/<file>.qml`, and the
//! values of QML singletons listed in the project's `qmldir` files. It reloads when
//! another file is opened and after each save, so edits to the data show at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use scene::list_model::ListElement;
use scene::placeholder::{qmldir_singletons, read_context_file, read_object_file};
use scene::PropValue;

use crate::simulation::{Simulation, Source as SimSource};

/// How often running simulated data moves on.
const FRAME: std::time::Duration = std::time::Duration::from_millis(33);

/// The folder placeholder data is kept in, beside the files that use it.
pub const DUMMY_FOLDER: &str = "dummydata";

/// What placeholder data gives one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placeholders {
    pub values: HashMap<String, PropValue>,
    pub models: HashMap<String, Vec<ListElement>>,
    /// The files read, for showing where values come from.
    pub sources: Vec<PathBuf>,
    /// The objects that run as simulated data: their published name and file.
    pub scripts: Vec<(String, PathBuf)>,
}

fn qml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|read| {
            read.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "qml"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Every `qmldir` under `root`, leaving out hidden and build folders and the design
/// tokens, which have their own view.
fn qmldirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for (path, is_dir) in crate::panels::files::list_dir(&dir) {
            if is_dir {
                if path
                    .file_name()
                    .is_some_and(|n| n != "Generated" && n != DUMMY_FOLDER)
                {
                    stack.push(path);
                }
            } else if path.file_name().is_some_and(|n| n == "qmldir") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Reads the placeholder data `file` sees: `dummydata` beside it and at the project
/// root, its context file, and the project's singletons.
pub fn load(file: &Path) -> Placeholders {
    let mut out = Placeholders::default();
    let Some(dir) = file.parent() else {
        return out;
    };
    let root = crate::panels::files::project_root(file).unwrap_or_else(|| dir.to_path_buf());
    let mut folders = vec![root.join(DUMMY_FOLDER)];
    if dir != root {
        // The file's own folder wins over the project's.
        folders.push(dir.join(DUMMY_FOLDER));
    }
    for folder in &folders {
        for path in qml_files(folder) {
            let (Some(name), Ok(text)) = (
                path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                std::fs::read_to_string(&path),
            ) else {
                continue;
            };
            let Some(data) = read_object_file(&text) else {
                continue;
            };
            if let Some(model) = data.model {
                out.models.insert(name.clone(), model);
            } else {
                out.scripts.push((name.clone(), path.clone()));
            }
            for (prop, value) in data.values {
                out.values.insert(format!("{name}.{prop}"), value);
            }
            out.sources.push(path);
        }
    }
    // The context file is named after the file, without `.ui` or `.qml`.
    let stem = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = stem
        .trim_end_matches(".qml")
        .trim_end_matches(".ui")
        .to_string();
    for folder in &folders {
        for name in [format!("{stem}.qml"), format!("{stem}.ui.qml")] {
            let path = folder.join("context").join(name);
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.values.extend(read_context_file(&text));
                out.sources.push(path);
            }
        }
    }
    for qmldir in qmldirs(&root) {
        let Ok(text) = std::fs::read_to_string(&qmldir) else {
            continue;
        };
        let folder = qmldir.parent().unwrap_or(&root);
        for (name, file) in qmldir_singletons(&text) {
            let path = folder.join(file);
            let Some(data) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| read_object_file(&t))
            else {
                continue;
            };
            for (prop, value) in data.values {
                out.values.insert(format!("{name}.{prop}"), value);
            }
            out.scripts.push((name, path.clone()));
            out.sources.push(path);
        }
    }
    out
}

/// Starts the simulated data objects `data` lists, reading them again from disk.
fn simulate(data: &Placeholders) -> Option<Simulation> {
    let sources: Vec<SimSource> = data
        .scripts
        .iter()
        .filter_map(|(name, path)| {
            Some(SimSource {
                name: name.clone(),
                text: std::fs::read_to_string(path).ok()?,
                dir: path.parent()?.to_path_buf(),
            })
        })
        .collect();
    Simulation::new(&sources)
}

/// Keeps the open file's placeholder data on the canvas.
pub struct PlaceholderStore {
    document: gpui::Entity<crate::document::Document>,
    /// The file, its serial and whether it had unsaved changes, when last loaded.
    seen: Option<(Option<PathBuf>, u64, bool)>,
    data: Placeholders,
    /// The singletons and placeholder objects, running.
    simulation: Option<Simulation>,
    /// Whether their timers run, moving the values on in the 2D view.
    playing: bool,
    ticker: Option<gpui::Task<()>>,
    /// Where what the simulation prints goes.
    output: Option<crate::output::Sink>,
}

impl PlaceholderStore {
    pub fn new(
        document: gpui::Entity<crate::document::Document>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        cx.observe(&document, |this, _, cx| this.follow_document(cx))
            .detach();
        let mut store = Self {
            document,
            seen: None,
            data: Placeholders::default(),
            simulation: None,
            playing: false,
            ticker: None,
            output: None,
        };
        store.follow_document(cx);
        store
    }

    fn follow_document(&mut self, cx: &mut gpui::Context<Self>) {
        let doc = self.document.read(cx);
        let seen = (
            doc.path().map(Path::to_path_buf),
            doc.file_serial(),
            doc.is_dirty(),
        );
        let reload = match &self.seen {
            None => true,
            // Another file, or a save (unsaved changes gone).
            Some((path, serial, dirty)) => {
                *path != seen.0 || *serial != seen.1 || (*dirty && !seen.2)
            }
        };
        let changed_dirt = self.seen.as_ref().is_some_and(|s| s.2 != seen.2);
        if !reload {
            if changed_dirt {
                self.seen = Some(seen);
            }
            return;
        }
        let data = seen.0.as_deref().map(load).unwrap_or_default();
        self.seen = Some(seen);
        // Scripts may have changed though the values did not, so the objects restart.
        self.simulation = simulate(&data);
        self.data = data;
        let models = Arc::new(self.data.models.clone());
        self.document
            .update(cx, |doc, cx| doc.set_models(models, cx));
        self.publish(cx);
        self.follow_playing(cx);
        cx.notify();
    }

    /// Sends what the simulation printed to the output log.
    pub fn set_output(&mut self, sink: crate::output::Sink) {
        self.output = Some(sink);
    }

    /// The values the file sees: the placeholder files' as read, with the running
    /// objects' current values over them.
    fn publish(&mut self, cx: &mut gpui::Context<Self>) {
        let mut values = self.data.values.clone();
        if let Some(simulation) = &mut self.simulation {
            values.extend(simulation.values());
            let messages = simulation.take_messages();
            if let Some(sink) = self.output.as_ref().filter(|_| !messages.is_empty()) {
                sink.lock()
                    .unwrap()
                    .extend(messages.into_iter().map(|text| crate::output::Line {
                        source: crate::output::Source::Preview,
                        error: text.starts_with("error:"),
                        text: format!("Simulated data: {text}"),
                    }));
            }
        }
        self.document
            .update(cx, |doc, cx| doc.set_globals("placeholder", values, cx));
    }

    /// Whether the simulated data has timers to run.
    pub fn has_timers(&self) -> bool {
        self.simulation.as_ref().is_some_and(Simulation::has_timers)
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Runs or pauses the simulated data's timers.
    pub fn set_playing(&mut self, playing: bool, cx: &mut gpui::Context<Self>) {
        self.playing = playing;
        self.follow_playing(cx);
        cx.notify();
    }

    /// Moves the simulated data on by `ms` milliseconds and shows the new values.
    pub fn advance(&mut self, ms: f64, cx: &mut gpui::Context<Self>) {
        let Some(simulation) = &mut self.simulation else {
            return;
        };
        simulation.advance(ms);
        self.publish(cx);
    }

    fn follow_playing(&mut self, cx: &mut gpui::Context<Self>) {
        if !(self.playing && self.has_timers()) {
            self.ticker = None;
            return;
        }
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            let mut last = std::time::Instant::now();
            loop {
                cx.background_executor().timer(FRAME).await;
                let now = std::time::Instant::now();
                // At least a frame, so a slow clock (or a test's) still moves on, and at
                // most a second, so a stall does not fire a burst.
                let ms = (now.duration_since(last).as_secs_f64() * 1000.)
                    .clamp(FRAME.as_secs_f64() * 1000., 1000.);
                last = now;
                if this.update(cx, |store, cx| store.advance(ms, cx)).is_err() {
                    break;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_comes_from_dummydata_context_and_singletons() {
        let dir = std::env::temp_dir().join(format!("placeholder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/dummydata/context")).unwrap();
        std::fs::create_dir_all(dir.join("imports/Data")).unwrap();
        std::fs::write(
            dir.join("Demo.qmlproject"),
            "import QmlProject\n\nProject {\n}\n",
        )
        .unwrap();
        let file = dir.join("content/Screen01.ui.qml");
        std::fs::write(&file, "import QtQuick\n\nItem {\n}\n").unwrap();
        std::fs::write(
            dir.join("content/dummydata/people.qml"),
            "import QtQuick\n\nListModel {\n    ListElement { name: \"Ariane\" }\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("content/dummydata/backend.qml"),
            "import QtQuick\n\nQtObject {\n    property string user: \"Ariane\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("content/dummydata/context/Screen01.qml"),
            "import QtQuick\nimport QmlDesigner\n\nDummyContextObject {\n    parent: Item {\n        width: 640\n        height: 300\n    }\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("imports/Data/qmldir"),
            "module Data\nsingleton Values 1.0 Values.qml\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("imports/Data/Values.qml"),
            "pragma Singleton\nimport QtQuick\n\nQtObject {\n    property real speed: 88\n}\n",
        )
        .unwrap();

        let data = load(&file);
        assert_eq!(data.models["people"].len(), 1);
        assert_eq!(
            data.values["backend.user"],
            PropValue::String("Ariane".into())
        );
        assert_eq!(data.values["parent.width"], PropValue::Number(640.));
        assert_eq!(data.values["Values.speed"], PropValue::Number(88.));
        assert_eq!(data.sources.len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn templates_make_placeholder_data_and_singletons() {
        use crate::templates::{create_file, FileTemplate};
        let dir = std::env::temp_dir().join(format!("placeholder-tpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let model = create_file(FileTemplate::PlaceholderData, "dataModel", &dir).unwrap();
        assert_eq!(model, dir.join("dummydata/dataModel.qml"));
        create_file(FileTemplate::DataSingleton, "Sim", &dir).unwrap();
        create_file(FileTemplate::DataSingleton, "More", &dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("qmldir")).unwrap(),
            "singleton Sim 1.0 Sim.qml\nsingleton More 1.0 More.qml\n"
        );
        let data = load(&dir.join("Main.qml"));
        assert_eq!(data.models["dataModel"].len(), 3);
        assert_eq!(data.values["Sim.value"], PropValue::Number(42.));
        assert_eq!(data.values["More.active"], PropValue::Bool(true));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
