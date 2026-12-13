//! The modules a file imports, as the Components view lists them, and adding and removing
//! them.

use crate::{Op, SceneDocument};

/// Qt modules offered by Add Module, besides those of the registered types.
pub const OFFERED_MODULES: &[&str] = &[
    "QtQuick",
    "QtQuick.Controls",
    "QtQuick.Layouts",
    "QtQuick.Shapes",
    "QtQuick.Effects",
    "QtQuick.Window",
    "QtQuick.Dialogs",
    "QtQuick.Timeline",
    "QtQuick.Particles",
    "QtQuick.VirtualKeyboard",
    "QtQuick.Studio.Components",
    "QtQuick.Studio.Effects",
    "QtQuick.Studio.DesignEffects",
    "QtQuick.Studio.LogicHelper",
    "QtQuick.Studio.MultiText",
    "QtQuick.Studio.EventSimulator",
    "QtQuick.Studio.EventSystem",
    "QtQml",
    "QtQml.Models",
    "QtQml.XmlListModel",
    "QtMultimedia",
    "QtCharts",
    "QtGraphs",
    "QtPositioning",
    "QtLocation",
    "QtWebEngine",
    "QtWebView",
    "QtSensors",
    "QtTextToSpeech",
];

/// Why a module cannot be removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveModuleError {
    NotImported,
    /// Items of these types, or design effects or timelines, still need it.
    InUse(Vec<String>),
}

impl SceneDocument {
    /// The modules the file imports, in the order they are written: the header's, then
    /// those added since. Quoted directory imports are left out.
    pub fn imported_modules(&self) -> Vec<String> {
        let header = self
            .qml
            .header
            .as_deref()
            .unwrap_or(super::write::DEFAULT_HEADER);
        let mut out: Vec<String> = super::header_imports(header).map(str::to_string).collect();
        for module in self.added_imports() {
            if !out.contains(module) {
                out.push(module.clone());
            }
        }
        out
    }

    /// Modules Add Module offers: the known ones the file does not import yet, sorted.
    pub fn importable_modules(&self) -> Vec<String> {
        let mut out: Vec<String> = OFFERED_MODULES
            .iter()
            .copied()
            .chain(self.types().iter().map(|info| info.module))
            .filter(|m| !m.is_empty() && !m.contains('/') && !self.has_import(m))
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// What in the file needs `module`: the item types from it, and design effects or
    /// timelines when they come from it.
    pub fn module_users(&self, module: &str) -> Vec<String> {
        let mut users: Vec<String> = self
            .items()
            .filter(|item| {
                self.types()
                    .get(&item.type_name)
                    .is_some_and(|info| info.module == module)
            })
            .map(|item| item.type_name.to_string())
            .collect();
        if module == crate::DESIGN_EFFECTS_MODULE && self.items().any(|i| i.effect.is_some()) {
            users.push("DesignEffect".into());
        }
        if module == "QtQuick.Timeline" && !self.timelines().is_empty() {
            users.push("Timeline".into());
        }
        users.sort();
        users.dedup();
        users
    }

    /// The ops that remove the import of `module`: dropping a line from the header, or an
    /// import added by an edit. Refused while something in the file needs the module.
    pub fn remove_module_ops(&self, module: &str) -> Result<Vec<Op>, RemoveModuleError> {
        if !self.has_import(module) {
            return Err(RemoveModuleError::NotImported);
        }
        let users = self.module_users(module);
        if !users.is_empty() {
            return Err(RemoveModuleError::InUse(users));
        }
        let mut ops = Vec::new();
        if self.added_imports().iter().any(|m| m == module) {
            ops.push(Op::RemoveImport {
                module: module.to_string(),
            });
        }
        let header = self
            .qml
            .header
            .as_deref()
            .unwrap_or(super::write::DEFAULT_HEADER);
        if super::header_imports(header).any(|m| m == module) {
            let kept: String = header
                .split_inclusive('\n')
                .filter(|line| super::header_imports(line).next() != Some(module))
                .collect();
            ops.push(Op::SetHeader { header: Some(kept) });
        }
        Ok(ops)
    }
}
