//! Design tokens: collections of color, number, string and flag variables, each with a
//! value per mode (theme). They are kept in the project's `Generated/DesignSystem` folder:
//! `tokens.json` holds them, and a QML singleton per collection plus a `qmldir` are
//! generated from it so the running app can bind to `Collection.colors.name`. The editor
//! resolves the active mode's values and hands them to the canvas.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[cfg(test)]
use scene::Rgba;
use scene::{PropKind, PropValue};
use serde::{Deserialize, Serialize};

/// The module design files import to use tokens.
pub const MODULE: &str = "Generated.DesignSystem";
/// The token folder, relative to the project folder.
pub const FOLDER: &str = "Generated/DesignSystem";
const TOKENS_FILE: &str = "tokens.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenKind {
    Color,
    Number,
    String,
    Flag,
}

impl TokenKind {
    pub const ALL: [TokenKind; 4] = [
        TokenKind::Color,
        TokenKind::Number,
        TokenKind::String,
        TokenKind::Flag,
    ];

    /// The group in binding paths, as in `Collection.colors.name`.
    pub fn category(self) -> &'static str {
        match self {
            TokenKind::Color => "colors",
            TokenKind::Number => "numbers",
            TokenKind::String => "strings",
            TokenKind::Flag => "flags",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TokenKind::Color => "Color",
            TokenKind::Number => "Number",
            TokenKind::String => "String",
            TokenKind::Flag => "Flag",
        }
    }

    fn qml_type(self) -> &'static str {
        match self {
            TokenKind::Color => "color",
            TokenKind::Number => "real",
            TokenKind::String => "string",
            TokenKind::Flag => "bool",
        }
    }

    fn default_value(self) -> &'static str {
        match self {
            TokenKind::Color => "#808080",
            TokenKind::Number => "0",
            TokenKind::String => "",
            TokenKind::Flag => "false",
        }
    }

    /// The token kind a property of `kind` can bind to.
    pub fn for_prop(kind: &PropKind) -> Option<TokenKind> {
        match kind {
            PropKind::Color => Some(TokenKind::Color),
            PropKind::Number => Some(TokenKind::Number),
            PropKind::String | PropKind::Url => Some(TokenKind::String),
            PropKind::Bool => Some(TokenKind::Flag),
            _ => None,
        }
    }

    /// The value `text` stands for, if it is a literal of this kind.
    fn literal(self, text: &str) -> Option<PropValue> {
        let text = text.trim();
        match self {
            TokenKind::Color => scene::eval::parse_color(text).map(PropValue::Color),
            TokenKind::Number => text
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(PropValue::Number),
            TokenKind::String => Some(PropValue::String(text.to_string())),
            TokenKind::Flag => match text {
                "true" => Some(PropValue::Bool(true)),
                "false" => Some(PropValue::Bool(false)),
                _ => None,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub kind: TokenKind,
    /// One value per mode, as typed: a literal, or another variable's path such as
    /// `Brand.colors.primary`.
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub name: String,
    pub modes: Vec<String>,
    /// The mode the editor shows and the app starts in.
    pub active: usize,
    pub variables: Vec<Variable>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenSet {
    pub collections: Vec<Collection>,
}

/// `text` as a QML string literal.
fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Whether `name` can name a collection, mode or variable.
pub fn valid_name(name: &str) -> bool {
    crate::templates::valid_name(name)
}

/// The first free `base`, `base1`, `base2`, ...
fn free(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|n| !taken(n))
        .expect("a name is free")
}

impl TokenSet {
    /// The token file of the project in `root`.
    pub fn file(root: &Path) -> PathBuf {
        root.join(FOLDER).join(TOKENS_FILE)
    }

    /// Reads the project's tokens; none if there is no token file.
    pub fn load(root: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(Self::file(root)) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes `tokens.json` and the generated QML. Collection files no longer in the set
    /// are removed.
    pub fn save(&self, root: &Path) -> Result<(), String> {
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(folder.join(TOKENS_FILE), json).map_err(|e| e.to_string())?;
        let files = self.qml_files();
        let keep: HashSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        if let Ok(read) = std::fs::read_dir(&folder) {
            for entry in read.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".qml") && !keep.contains(name.as_str()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        for (name, text) in files {
            std::fs::write(folder.join(name), text).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn add_collection(&mut self) -> usize {
        let name = free("Collection", |n| {
            self.collections.iter().any(|c| c.name == n)
        });
        self.collections.push(Collection {
            name,
            modes: vec!["Default".into()],
            active: 0,
            variables: Vec::new(),
        });
        self.collections.len() - 1
    }

    /// Every variable path, such as `Brand.colors.primary`, with its kind.
    pub fn paths(&self) -> Vec<(String, TokenKind)> {
        self.collections
            .iter()
            .flat_map(|c| {
                c.variables.iter().map(move |v| {
                    (
                        format!("{}.{}.{}", c.name, v.kind.category(), v.name),
                        v.kind,
                    )
                })
            })
            .collect()
    }

    /// Each variable's value in its collection's active mode, by path. References to other
    /// variables are followed; a cycle or a wrong kind leaves the variable out.
    pub fn resolve(&self) -> HashMap<String, PropValue> {
        let mut raw: HashMap<String, (TokenKind, String)> = HashMap::new();
        for c in &self.collections {
            for v in &c.variables {
                let text = v
                    .values
                    .get(c.active)
                    .or(v.values.first())
                    .cloned()
                    .unwrap_or_default();
                raw.insert(
                    format!("{}.{}.{}", c.name, v.kind.category(), v.name),
                    (v.kind, text),
                );
            }
        }
        let mut out = HashMap::new();
        for (path, (kind, _)) in &raw {
            let mut seen = HashSet::new();
            let mut current = path.clone();
            let value = loop {
                if !seen.insert(current.clone()) {
                    break None;
                }
                let Some((k, text)) = raw.get(&current) else {
                    break None;
                };
                if k != kind {
                    break None;
                }
                let text = text.trim();
                if raw.contains_key(text) {
                    current = text.to_string();
                    continue;
                }
                break kind.literal(text);
            };
            if let Some(value) = value {
                out.insert(path.clone(), value);
            }
        }
        out
    }

    /// Checks `text` as a value of `kind`: a literal or another variable's path of the same
    /// kind. Returns a message for the status bar when it is neither.
    pub fn check_value(&self, kind: TokenKind, text: &str) -> Result<(), String> {
        let text = text.trim();
        if self.paths().iter().any(|(p, k)| p == text && *k == kind) || kind.literal(text).is_some()
        {
            Ok(())
        } else {
            Err(format!(
                "\"{text}\" is not a {} value",
                kind.label().to_lowercase()
            ))
        }
    }

    /// The generated files: `qmldir` and one singleton per collection with variables.
    pub fn qml_files(&self) -> Vec<(String, String)> {
        let paths: HashSet<String> = self.paths().into_iter().map(|(p, _)| p).collect();
        let used: Vec<&Collection> = self
            .collections
            .iter()
            .filter(|c| !c.variables.is_empty())
            .collect();
        let mut qmldir = format!("module {MODULE}\n");
        for c in &used {
            qmldir.push_str(&format!("singleton {0} 1.0 {0}.qml\n", c.name));
        }
        let mut files = vec![("qmldir".to_string(), qmldir)];
        for c in used {
            files.push((format!("{}.qml", c.name), collection_qml(c, &paths)));
        }
        files
    }
}

/// A value as QML source: a reference stays as it is, a literal is written by kind.
fn value_source(kind: TokenKind, text: &str, paths: &HashSet<String>) -> String {
    let text = text.trim();
    if paths.contains(text) {
        return text.to_string();
    }
    match (kind, kind.literal(text)) {
        (TokenKind::Color, Some(PropValue::Color(c))) => format!("\"{}\"", c.to_hex()),
        (TokenKind::Number, Some(PropValue::Number(n))) => PropValue::Number(n).display(),
        (TokenKind::Flag, Some(PropValue::Bool(b))) => b.to_string(),
        (TokenKind::String, _) => quote(text),
        _ => quote(kind.default_value()),
    }
}

fn collection_qml(c: &Collection, paths: &HashSet<String>) -> String {
    let mut out = format!(
        "// Generated from tokens.json by Design Studio. Edit the tokens in the Design Tokens view.\npragma Singleton\nimport QtQuick\n\nQtObject {{\n    id: collection\n\n    // One of: {}\n    property string currentTheme: {}\n",
        c.modes.join(", "),
        quote(c.modes.get(c.active).map_or("", String::as_str))
    );
    for kind in TokenKind::ALL {
        let vars: Vec<&Variable> = c.variables.iter().filter(|v| v.kind == kind).collect();
        if vars.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "\n    readonly property QtObject {}: QtObject {{\n",
            kind.category()
        ));
        for v in vars {
            // The last mode is the fallback; earlier ones are tested in order.
            let mut expr = String::new();
            let count = c.modes.len().max(1);
            for (ix, mode) in c.modes.iter().enumerate().take(count - 1) {
                let value = v.values.get(ix).map_or("", String::as_str);
                expr.push_str(&format!(
                    "collection.currentTheme === {} ? {} : ",
                    quote(mode),
                    value_source(kind, value, paths)
                ));
            }
            let last = v.values.get(count - 1).map_or("", String::as_str);
            expr.push_str(&value_source(kind, last, paths));
            out.push_str(&format!(
                "        readonly property {} {}: {}\n",
                kind.qml_type(),
                v.name,
                expr
            ));
        }
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    out
}

impl Collection {
    pub fn add_variable(&mut self, kind: TokenKind) -> usize {
        let base = match kind {
            TokenKind::Color => "color",
            TokenKind::Number => "number",
            TokenKind::String => "text",
            TokenKind::Flag => "flag",
        };
        let name = free(base, |n| self.variables.iter().any(|v| v.name == n));
        self.variables.push(Variable {
            name,
            kind,
            values: vec![kind.default_value().to_string(); self.modes.len()],
        });
        self.variables.len() - 1
    }

    /// Adds a mode with the first mode's values.
    pub fn add_mode(&mut self) {
        let name = free("Mode", |n| self.modes.iter().any(|m| m == n));
        self.modes.push(name);
        for v in &mut self.variables {
            let first = v.values.first().cloned().unwrap_or_default();
            v.values.push(first);
        }
    }

    /// Removes mode `index`, unless it is the last one.
    pub fn remove_mode(&mut self, index: usize) {
        if self.modes.len() <= 1 || index >= self.modes.len() {
            return;
        }
        self.modes.remove(index);
        for v in &mut self.variables {
            if index < v.values.len() {
                v.values.remove(index);
            }
        }
        self.active = self.active.min(self.modes.len() - 1);
    }
}

/// The open project's tokens, loaded when the edited file's project changes. Every change
/// is saved at once and its values handed to the canvas.
pub struct TokenStore {
    document: gpui::Entity<crate::document::Document>,
    root: Option<PathBuf>,
    set: TokenSet,
}

impl TokenStore {
    pub fn new(
        document: gpui::Entity<crate::document::Document>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        cx.observe(&document, |this, _, cx| this.follow_document(cx))
            .detach();
        let mut store = Self {
            document,
            root: None,
            set: TokenSet::default(),
        };
        store.follow_document(cx);
        store
    }

    /// The project folder tokens are kept in, if the file has been saved.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn set(&self) -> &TokenSet {
        &self.set
    }

    fn follow_document(&mut self, cx: &mut gpui::Context<Self>) {
        let root = self
            .document
            .read(cx)
            .path()
            .and_then(crate::panels::files::project_root);
        if root == self.root {
            return;
        }
        self.root = root;
        self.set = match self.root.as_deref().map(TokenSet::load) {
            Some(Ok(set)) => set,
            Some(Err(err)) => {
                let message = format!("Could not read the design tokens: {err}");
                self.document
                    .update(cx, |doc, cx| doc.report_error(message, cx));
                TokenSet::default()
            }
            None => TokenSet::default(),
        };
        self.publish(cx);
        cx.notify();
    }

    fn publish(&self, cx: &mut gpui::Context<Self>) {
        let values = std::sync::Arc::new(self.set.resolve());
        self.document
            .update(cx, |doc, cx| doc.set_globals(values, cx));
    }

    /// Changes the tokens, saves them and updates the canvas. Without a saved file there is
    /// nowhere to keep them, and nothing changes.
    pub fn edit(&mut self, cx: &mut gpui::Context<Self>, change: impl FnOnce(&mut TokenSet)) {
        let Some(root) = self.root.clone() else {
            self.document.update(cx, |doc, cx| {
                doc.report_error(
                    "Save the file in a project folder to keep design tokens",
                    cx,
                )
            });
            return;
        };
        let mut set = self.set.clone();
        change(&mut set);
        if set == self.set {
            return;
        }
        if let Err(err) = set.save(&root) {
            let message = format!("Could not save the design tokens: {err}");
            self.document
                .update(cx, |doc, cx| doc.report_error(message, cx));
            return;
        }
        self.set = set;
        self.publish(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TokenSet {
        let mut set = TokenSet::default();
        let c = set.add_collection();
        let brand = &mut set.collections[c];
        brand.name = "Brand".into();
        brand.modes = vec!["Light".into()];
        let primary = brand.add_variable(TokenKind::Color);
        brand.variables[primary].name = "primary".into();
        brand.variables[primary].values = vec!["#ff0000".into()];
        brand.add_mode();
        brand.modes[1] = "Dark".into();
        brand.variables[primary].values[1] = "#880000".into();
        let bg = brand.add_variable(TokenKind::Color);
        brand.variables[bg].name = "background".into();
        brand.variables[bg].values = vec!["Brand.colors.primary".into(), "black".into()];
        let size = brand.add_variable(TokenKind::Number);
        brand.variables[size].name = "size".into();
        brand.variables[size].values = vec!["12".into(), "14".into()];
        set
    }

    #[test]
    fn values_follow_the_active_mode_and_references() {
        let mut set = sample();
        let values = set.resolve();
        assert_eq!(
            values["Brand.colors.primary"],
            PropValue::Color(Rgba::rgb(0xff0000))
        );
        assert_eq!(
            values["Brand.colors.background"],
            PropValue::Color(Rgba::rgb(0xff0000))
        );
        assert_eq!(values["Brand.numbers.size"], PropValue::Number(12.));
        set.collections[0].active = 1;
        let values = set.resolve();
        assert_eq!(
            values["Brand.colors.background"],
            PropValue::Color(Rgba::rgb(0x000000))
        );
        assert_eq!(values["Brand.numbers.size"], PropValue::Number(14.));

        // A cycle leaves both out instead of looping.
        let vars = &mut set.collections[0].variables;
        vars[0].values[1] = "Brand.colors.background".into();
        vars[1].values[1] = "Brand.colors.primary".into();
        let values = set.resolve();
        assert!(!values.contains_key("Brand.colors.primary"));
        assert!(set
            .check_value(TokenKind::Number, "Brand.colors.primary")
            .is_err());
        assert!(set
            .check_value(TokenKind::Color, "Brand.colors.primary")
            .is_ok());
        assert!(set.check_value(TokenKind::Flag, "maybe").is_err());
    }

    #[test]
    fn generated_qml_switches_on_the_theme() {
        let files = sample().qml_files();
        assert_eq!(
            files[0].1,
            "module Generated.DesignSystem\nsingleton Brand 1.0 Brand.qml\n"
        );
        let brand = &files[1].1;
        assert!(
            brand.contains("property string currentTheme: \"Light\"\n"),
            "{brand}"
        );
        assert!(brand.contains(
            "readonly property color primary: collection.currentTheme === \"Light\" ? \"#ff0000\" : \"#880000\"\n"
        ), "{brand}");
        assert!(brand.contains(
            "readonly property color background: collection.currentTheme === \"Light\" ? Brand.colors.primary : \"#000000\"\n"
        ), "{brand}");
        assert!(brand.contains(
            "readonly property QtObject numbers: QtObject {\n        readonly property real size:"
        ));
    }

    #[test]
    fn modes_and_files_round_trip() {
        let dir = std::env::temp_dir().join(format!("studio-tokens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(TokenSet::load(&dir).unwrap(), TokenSet::default());
        let mut set = sample();
        set.save(&dir).unwrap();
        assert!(dir.join("Generated/DesignSystem/Brand.qml").is_file());
        assert_eq!(TokenSet::load(&dir).unwrap(), set);
        set.collections[0].name = "Theme".into();
        set.save(&dir).unwrap();
        assert!(!dir.join("Generated/DesignSystem/Brand.qml").exists());
        assert!(dir.join("Generated/DesignSystem/Theme.qml").is_file());

        let c = &mut set.collections[0];
        c.active = 1;
        c.remove_mode(0);
        assert_eq!(c.modes, ["Dark"]);
        assert_eq!(c.active, 0);
        assert_eq!(c.variables[0].values, ["#880000"]);
        c.remove_mode(0);
        assert_eq!(c.modes.len(), 1, "the last mode stays");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
