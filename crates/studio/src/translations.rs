//! Translations: the project's languages and the translation of each `qsTr` source text
//! or `qsTrId` id, kept in `i18n/translations.json` in Qt Design Studio's JSON format (a
//! `translatables` list of `trId` and per-language `translations`, plus the language list).
//! From it the editor previews a language on the canvas, writes Qt `.ts` files, imports and
//! exports JSON, and tests a file for missing translations and text that no longer fits.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use scene::eval::{TextMeasure, TRANSLATION_PREFIX};
use scene::{Evaluator, ItemId, PropValue, SceneDocument};
use serde::{Deserialize, Serialize};

/// The folder translations are kept in, relative to the project folder.
pub const FOLDER: &str = "i18n";
const FILE: &str = "translations.json";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Translations {
    pub languages: Vec<String>,
    /// Translations by key (source text or id), then by language.
    pub entries: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Serialize, Deserialize)]
struct JsonFile {
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    translatables: Vec<JsonEntry>,
}

#[derive(Serialize, Deserialize)]
struct JsonEntry {
    #[serde(rename = "trId")]
    tr_id: String,
    #[serde(default)]
    translations: Vec<JsonTranslation>,
}

#[derive(Serialize, Deserialize)]
struct JsonTranslation {
    language: String,
    translation: String,
}

/// A string in a file marked for translation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translatable {
    pub item: ItemId,
    pub prop: String,
    /// The source text of `qsTr`, or the id of `qsTrId`.
    pub key: String,
    pub by_id: bool,
}

const QM_MAGIC: [u8; 16] = [
    0x3C, 0xB8, 0x64, 0x18, 0xCA, 0xEF, 0x9C, 0x95, 0xCD, 0x21, 0x1C, 0xBF, 0x60, 0xA1, 0xBD, 0xDD,
];
const QM_END: u8 = 1;
const QM_TRANSLATION: u8 = 3;
const QM_SOURCE_TEXT: u8 = 6;
const QM_CONTEXT: u8 = 7;
const QM_COMMENT: u8 = 8;

/// A tagged field of a `.qm` message: tag, big-endian length, bytes.
fn qm_tag(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// A section of a `.qm` file: tag, big-endian length, bytes.
fn qm_section(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) {
    qm_tag(out, tag, bytes);
}

/// The ELF hash Qt's translator looks messages up by (source text then comment, here
/// always empty), never 0.
fn elf_hash(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in bytes {
        h = (h << 4).wrapping_add(u32::from(b));
        let g = h & 0xf000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// How a translatable string fared in a test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestResult {
    Success,
    Missing,
    Exceeds,
}

impl TestResult {
    pub fn label(self) -> &'static str {
        match self {
            TestResult::Success => "Success",
            TestResult::Missing => "Missing translation",
            TestResult::Exceeds => "Exceeds boundaries",
        }
    }

    pub fn color(self) -> scene::Rgba {
        scene::Rgba::rgb(match self {
            TestResult::Success => 0x2e9e4f,
            TestResult::Missing => 0xd93025,
            TestResult::Exceeds => 0xf29900,
        })
    }
}

/// The key of `qsTr("text")` or `qsTrId("id")`, with whether it is an id.
pub fn parse_translatable(source: &str) -> Option<(String, bool)> {
    let source = source.trim();
    let (rest, by_id) = if let Some(rest) = source.strip_prefix("qsTrId(") {
        (rest, true)
    } else {
        (source.strip_prefix("qsTr(")?, false)
    };
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut key = String::new();
    let mut chars = rest[1..].chars();
    loop {
        match chars.next()? {
            '\\' => match chars.next()? {
                'n' => key.push('\n'),
                't' => key.push('\t'),
                c => key.push(c),
            },
            c if c == quote => break,
            c => key.push(c),
        }
    }
    let tail = chars.as_str().trim_start();
    (tail.starts_with(')') || tail.starts_with(',')).then_some((key, by_id))
}

thread_local! {
    // Per thread: the UI runs on one, and each test has its own.
    static AUTO_WRAP: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether text typed into text properties is saved wrapped in `qsTr()`.
pub fn auto_wrap() -> bool {
    AUTO_WRAP.with(std::cell::Cell::get)
}

pub fn set_auto_wrap(on: bool) {
    AUTO_WRAP.with(|cell| cell.set(on));
}

/// Properties whose text is shown to people, so it is worth translating.
pub fn is_display_text(prop: &str) -> bool {
    matches!(prop, "text" | "title" | "placeholderText" | "label")
}

/// `text` wrapped for translation: `qsTr("text")`.
pub fn wrap(text: &str) -> String {
    format!(
        "qsTr(\"{}\")",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

/// The strings in `doc` marked for translation, in item order.
pub fn translatables(doc: &SceneDocument) -> Vec<Translatable> {
    let mut out = Vec::new();
    for item in doc.flatten().into_iter().filter_map(|(id, _)| doc.item(id)) {
        for (prop, value) in &item.props {
            if let PropValue::Binding(expr) = value {
                if let Some((key, by_id)) = parse_translatable(&expr.source) {
                    out.push(Translatable {
                        item: item.id,
                        prop: prop.clone(),
                        key,
                        by_id,
                    });
                }
            }
        }
    }
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Translations {
    pub fn file(root: &Path) -> PathBuf {
        root.join(FOLDER).join(FILE)
    }

    pub fn load(root: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(Self::file(root)) {
            Ok(text) => Self::from_json(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        std::fs::write(folder.join(FILE), self.to_json(None)).map_err(|e| e.to_string())
    }

    /// Reads Qt Design Studio's translation JSON. Languages are those listed, plus any
    /// that a translation uses.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let file: JsonFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut out = Self {
            languages: file.languages,
            entries: BTreeMap::new(),
        };
        for entry in file.translatables {
            let map = out.entries.entry(entry.tr_id).or_default();
            for t in entry.translations {
                if !out.languages.contains(&t.language) {
                    out.languages.push(t.language.clone());
                }
                map.insert(t.language, t.translation);
            }
        }
        Ok(out)
    }

    /// The translations as JSON, all of them or only those of `keys`.
    pub fn to_json(&self, keys: Option<&[String]>) -> String {
        let translatables = self
            .entries
            .iter()
            .filter(|(key, _)| keys.is_none_or(|keys| keys.contains(key)))
            .map(|(key, map)| JsonEntry {
                tr_id: key.clone(),
                translations: map
                    .iter()
                    .map(|(language, translation)| JsonTranslation {
                        language: language.clone(),
                        translation: translation.clone(),
                    })
                    .collect(),
            })
            .collect();
        serde_json::to_string_pretty(&JsonFile {
            languages: self.languages.clone(),
            translatables,
        })
        .unwrap_or_default()
    }

    /// Adds `other`'s languages and translations; theirs win where both have one.
    pub fn merge(&mut self, other: Translations) {
        for language in other.languages {
            if !self.languages.contains(&language) {
                self.languages.push(language);
            }
        }
        for (key, map) in other.entries {
            self.entries.entry(key).or_default().extend(map);
        }
    }

    pub fn get(&self, key: &str, language: &str) -> Option<&str> {
        self.entries
            .get(key)?
            .get(language)
            .map(String::as_str)
            .filter(|t| !t.is_empty())
    }

    pub fn set(&mut self, key: &str, language: &str, text: String) {
        let map = self.entries.entry(key.to_string()).or_default();
        if text.is_empty() {
            map.remove(language);
        } else {
            map.insert(language.to_string(), text);
        }
    }

    /// What `qsTr` and `qsTrId` return while `language` is previewed.
    pub fn globals(&self, language: Option<&str>) -> HashMap<String, PropValue> {
        let Some(language) = language else {
            return HashMap::new();
        };
        self.entries
            .iter()
            .filter_map(|(key, map)| {
                let text = map.get(language).filter(|t| !t.is_empty())?;
                Some((
                    format!("{TRANSLATION_PREFIX}{key}"),
                    PropValue::String(text.clone()),
                ))
            })
            .collect()
    }

    /// A Qt Linguist `.ts` file for `language`, with the strings of each named file.
    pub fn ts_file(&self, language: &str, files: &[(String, Vec<Translatable>)]) -> String {
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE TS>\n<TS version=\"2.1\" language=\"{}\">\n",
            xml_escape(language)
        );
        for (context, strings) in files {
            out.push_str(&format!(
                "<context>\n    <name>{}</name>\n",
                xml_escape(context)
            ));
            let mut seen = Vec::new();
            for t in strings {
                if seen.contains(&(&t.key, t.by_id)) {
                    continue;
                }
                seen.push((&t.key, t.by_id));
                let translation = match self.get(&t.key, language) {
                    Some(text) => format!("<translation>{}</translation>", xml_escape(text)),
                    None => "<translation type=\"unfinished\"></translation>".to_string(),
                };
                if t.by_id {
                    out.push_str(&format!(
                        "    <message id=\"{0}\">\n        <source>{0}</source>\n        {translation}\n    </message>\n",
                        xml_escape(&t.key)
                    ));
                } else {
                    out.push_str(&format!(
                        "    <message>\n        <source>{}</source>\n        {translation}\n    </message>\n",
                        xml_escape(&t.key)
                    ));
                }
            }
            out.push_str("</context>\n");
        }
        out.push_str("</TS>\n");
        out
    }

    /// A compiled Qt translation (`.qm`) for `language`, as `lrelease` writes it from the
    /// `.ts` file: what the running app loads with `QTranslator`. Untranslated strings are
    /// left out, so they show in the source language.
    pub fn qm_file(&self, language: &str, files: &[(String, Vec<Translatable>)]) -> Vec<u8> {
        // (hash, message bytes), one per translated string and context.
        let mut messages: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut seen = Vec::new();
        for (context, strings) in files {
            for t in strings {
                let context = if t.by_id { "" } else { context.as_str() };
                if seen.contains(&(context, &t.key)) {
                    continue;
                }
                let Some(text) = self.get(&t.key, language) else {
                    continue;
                };
                seen.push((context, &t.key));
                let mut m = Vec::new();
                let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
                qm_tag(&mut m, QM_TRANSLATION, &utf16);
                qm_tag(&mut m, QM_SOURCE_TEXT, t.key.as_bytes());
                qm_tag(&mut m, QM_COMMENT, b"");
                if !context.is_empty() {
                    qm_tag(&mut m, QM_CONTEXT, context.as_bytes());
                }
                m.push(QM_END);
                messages.push((elf_hash(t.key.as_bytes()), m));
            }
        }
        messages.sort_by_key(|(hash, _)| *hash);
        let mut hashes = Vec::new();
        let mut block = Vec::new();
        for (hash, m) in &messages {
            hashes.extend_from_slice(&hash.to_be_bytes());
            hashes.extend_from_slice(&(block.len() as u32).to_be_bytes());
            block.extend_from_slice(m);
        }
        let mut out = QM_MAGIC.to_vec();
        qm_section(&mut out, 0xa7, language.as_bytes());
        qm_section(&mut out, 0x42, &hashes);
        qm_section(&mut out, 0x69, &block);
        out
    }

    /// Tests each translatable string of `doc`: missing in some language, or wider than
    /// its Text item in some language, or fine.
    pub fn test(
        &self,
        doc: &SceneDocument,
        measure: &dyn TextMeasure,
    ) -> Vec<(Translatable, TestResult)> {
        let eval = Evaluator::with_measure(doc, None, measure);
        translatables(doc)
            .into_iter()
            .map(|t| {
                let missing = self.languages.is_empty()
                    || self.languages.iter().any(|l| self.get(&t.key, l).is_none());
                let result = if missing {
                    TestResult::Missing
                } else {
                    let is_text = doc.item(t.item).is_some_and(|item| {
                        matches!(
                            item.type_name.as_str(),
                            "Text" | "Label" | "TextEdit" | "TextInput"
                        )
                    });
                    let width = eval.geometry(t.item).size.x;
                    let font = eval.font(t.item);
                    let exceeds = is_text
                        && t.prop == "text"
                        && width > 0.
                        && self.languages.iter().any(|l| {
                            let text = self.get(&t.key, l).unwrap_or(&t.key);
                            measure.measure(text, &font, None).x > width + 0.5
                        });
                    if exceeds {
                        TestResult::Exceeds
                    } else {
                        TestResult::Success
                    }
                };
                (t, result)
            })
            .collect()
    }
}

/// The JSON report Qt Design Studio writes for a test: each failing string with its error
/// type and where it is.
pub fn report_json(doc: &SceneDocument, results: &[(Translatable, TestResult)]) -> String {
    let errors: Vec<serde_json::Value> = results
        .iter()
        .filter(|(_, r)| *r != TestResult::Success)
        .map(|(t, r)| {
            serde_json::json!({
                "component": doc.item(t.item).map(|i| i.name.clone()).unwrap_or_default(),
                "property": t.prop,
                "trId": t.key,
                "errorType": match r {
                    TestResult::Missing => "Missing",
                    _ => "Exceeds",
                },
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "errors": errors })).unwrap_or_default()
}

/// Whether `name` can name a language: a locale code such as `fi` or `pt_BR`.
pub fn valid_language(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The scene files of a project, in path order, leaving out hidden and build folders and
/// the generated design system.
pub fn project_scene_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for (path, is_dir) in crate::panels::files::list_dir(&dir) {
            if is_dir {
                if path.file_name().is_some_and(|n| n != "Generated") {
                    stack.push(path);
                }
            } else if crate::panels::files::is_scene_file(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

impl Translations {
    pub fn add_language(&mut self, language: &str) -> bool {
        if !valid_language(language) || self.languages.iter().any(|l| l == language) {
            return false;
        }
        self.languages.push(language.to_string());
        true
    }

    /// Removes `language` and its translations.
    pub fn remove_language(&mut self, language: &str) {
        self.languages.retain(|l| l != language);
        for map in self.entries.values_mut() {
            map.remove(language);
        }
        self.entries.retain(|_, map| !map.is_empty());
    }
}

/// The project's translations, loaded from the project of the open file, and the language
/// previewed on the canvas.
pub struct TranslationStore {
    document: gpui::Entity<crate::document::Document>,
    root: Option<PathBuf>,
    translations: Translations,
    preview: Option<String>,
}

impl TranslationStore {
    pub fn new(
        document: gpui::Entity<crate::document::Document>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        cx.observe(&document, |this, _, cx| this.follow_document(cx))
            .detach();
        let mut store = Self {
            document,
            root: None,
            translations: Translations::default(),
            preview: None,
        };
        store.follow_document(cx);
        store
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn translations(&self) -> &Translations {
        &self.translations
    }

    /// The language shown on the canvas; `None` shows the source text.
    pub fn preview(&self) -> Option<&str> {
        self.preview.as_deref()
    }

    pub fn set_preview(&mut self, language: Option<String>, cx: &mut gpui::Context<Self>) {
        if self.preview != language {
            self.preview = language;
            self.publish(cx);
            cx.notify();
        }
    }

    fn report(&self, message: String, cx: &mut gpui::Context<Self>) {
        self.document
            .update(cx, |doc, cx| doc.report_error(message, cx));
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
        self.translations = match self.root.as_deref().map(Translations::load) {
            Some(Ok(t)) => t,
            Some(Err(err)) => {
                self.report(format!("Could not read the translations: {err}"), cx);
                Translations::default()
            }
            None => Translations::default(),
        };
        if self
            .preview
            .as_ref()
            .is_some_and(|p| !self.translations.languages.contains(p))
        {
            self.preview = None;
        }
        self.publish(cx);
        cx.notify();
    }

    fn publish(&self, cx: &mut gpui::Context<Self>) {
        let values = self.translations.globals(self.preview.as_deref());
        self.document
            .update(cx, |doc, cx| doc.set_globals("translations", values, cx));
    }

    /// Changes the translations, saves them and updates the canvas. Without a saved file
    /// there is nowhere to keep them, and nothing changes.
    pub fn edit(&mut self, cx: &mut gpui::Context<Self>, change: impl FnOnce(&mut Translations)) {
        let Some(root) = self.root.clone() else {
            self.report(
                "Save the file in a project folder to keep translations".into(),
                cx,
            );
            return;
        };
        let mut t = self.translations.clone();
        change(&mut t);
        if t == self.translations {
            return;
        }
        if let Err(err) = t.save(&root) {
            self.report(format!("Could not save the translations: {err}"), cx);
            return;
        }
        self.translations = t;
        if self
            .preview
            .as_ref()
            .is_some_and(|p| !self.translations.languages.contains(p))
        {
            self.preview = None;
        }
        self.publish(cx);
        cx.notify();
    }

    /// Merges translation JSON from `path`. Returns how many strings it held.
    pub fn import(&mut self, path: &Path, cx: &mut gpui::Context<Self>) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let other = Translations::from_json(&text)?;
        let count = other.entries.len();
        self.edit(cx, |t| t.merge(other));
        Ok(count)
    }

    /// The marked strings of each scene file in the project, by file name. The open
    /// file's come from the editor, so unsaved changes count.
    pub fn project_strings(&self, cx: &gpui::App) -> Vec<(String, Vec<Translatable>)> {
        let doc = self.document.read(cx);
        let current = doc.path().map(Path::to_path_buf);
        let mut files = self
            .root
            .as_deref()
            .map(project_scene_files)
            .unwrap_or_default();
        if let Some(current) = &current {
            if !files.contains(current) {
                files.push(current.clone());
            }
        }
        files
            .into_iter()
            .filter_map(|path| {
                let context = path.file_stem()?.to_string_lossy().into_owned();
                let strings = if Some(&path) == current.as_ref() {
                    translatables(doc.scene())
                } else {
                    let text = std::fs::read_to_string(&path).ok()?;
                    translatables(&SceneDocument::from_qml(&text).ok()?.document)
                };
                Some((context, strings))
            })
            .collect()
    }

    /// Writes `i18n/qml_<language>.qm` for every language, the compiled translations the
    /// app loads. Returns the files written.
    pub fn generate_qm(&self, cx: &gpui::App) -> Result<Vec<PathBuf>, String> {
        let root = self
            .root
            .as_deref()
            .ok_or("Save the file in a project folder first")?;
        if self.translations.languages.is_empty() {
            return Err("Add a language first".into());
        }
        let files = self.project_strings(cx);
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut written = Vec::new();
        for language in &self.translations.languages {
            let path = folder.join(format!("qml_{language}.qm"));
            std::fs::write(&path, self.translations.qm_file(language, &files))
                .map_err(|e| e.to_string())?;
            written.push(path);
        }
        Ok(written)
    }

    /// Writes `i18n/qml_<language>.ts` for every language. Returns the files written.
    pub fn generate_ts(&self, cx: &gpui::App) -> Result<Vec<PathBuf>, String> {
        let root = self
            .root
            .as_deref()
            .ok_or("Save the file in a project folder first")?;
        if self.translations.languages.is_empty() {
            return Err("Add a language first".into());
        }
        let files = self.project_strings(cx);
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut written = Vec::new();
        for language in &self.translations.languages {
            let path = folder.join(format!("qml_{language}.ts"));
            std::fs::write(&path, self.translations.ts_file(language, &files))
                .map_err(|e| e.to_string())?;
            written.push(path);
        }
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qm_files_hold_the_translated_strings_where_qt_looks_them_up() {
        let mut t = Translations::default();
        t.add_language("fi");
        t.set("Hello", "fi", "Hei".into());
        t.set("translation_password", "fi", "Salasana ✓".into());
        let files = vec![(
            "Screen01".to_string(),
            vec![
                Translatable {
                    item: ItemId::from_qml_id("a"),
                    prop: "text".into(),
                    key: "Hello".into(),
                    by_id: false,
                },
                Translatable {
                    item: ItemId::from_qml_id("b"),
                    prop: "text".into(),
                    key: "translation_password".into(),
                    by_id: true,
                },
                Translatable {
                    item: ItemId::from_qml_id("c"),
                    prop: "text".into(),
                    key: "Untranslated".into(),
                    by_id: false,
                },
            ],
        )];
        let qm = t.qm_file("fi", &files);
        assert_eq!(&qm[..16], &QM_MAGIC);
        // Qt's ELF hash, never 0.
        assert_eq!(elf_hash(b"Hello"), 0x004e_c32f);
        assert_eq!(elf_hash(b""), 1);
        // The language section, then two hashes, sorted, then the messages.
        assert_eq!(&qm[16..23], &[0xa7, 0, 0, 0, 2, b'f', b'i']);
        assert_eq!(qm[23], 0x42);
        assert_eq!(u32::from_be_bytes(qm[24..28].try_into().unwrap()), 16);
        let first = u32::from_be_bytes(qm[28..32].try_into().unwrap());
        let second = u32::from_be_bytes(qm[36..40].try_into().unwrap());
        assert!(first < second);
        let utf16: Vec<u8> = "Hei".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert!(qm.windows(utf16.len()).any(|w| w == utf16.as_slice()));
        assert!(!qm.windows(12).any(|w| w == b"Untranslated"));
        if let Some(out) = std::env::var_os("QM_OUT") {
            std::fs::write(out, &qm).unwrap();
        }
    }

    const FILE: &str = "import QtQuick\n\nRectangle {\n    id: root\n    width: 400\n    height: 200\n\n    Text {\n        id: title\n        width: 60\n        text: qsTr(\"Hello\")\n        font.pixelSize: 20\n    }\n\n    Text {\n        id: password\n        text: qsTrId(\"translation_password\")\n    }\n\n    Text {\n        id: plain\n        text: \"Not marked\"\n    }\n}\n";

    #[test]
    fn marked_strings_are_found_and_wrapped() {
        assert_eq!(
            parse_translatable("qsTr(\"Hi \\\"you\\\"\")"),
            Some(("Hi \"you\"".into(), false))
        );
        assert_eq!(
            parse_translatable("qsTrId('id_1')"),
            Some(("id_1".into(), true))
        );
        assert_eq!(
            parse_translatable("qsTr(\"a\", \"ctx\")"),
            Some(("a".into(), false))
        );
        assert_eq!(parse_translatable("qsTr(name)"), None);
        assert_eq!(parse_translatable("\"plain\""), None);
        assert_eq!(
            parse_translatable(&wrap("say \"hi\"\n")),
            Some(("say \"hi\"\n".into(), false))
        );

        let doc = SceneDocument::from_qml(FILE).unwrap().document;
        let found: Vec<(String, bool)> = translatables(&doc)
            .into_iter()
            .map(|t| (t.key, t.by_id))
            .collect();
        assert_eq!(
            found,
            [
                ("Hello".to_string(), false),
                ("translation_password".to_string(), true)
            ]
        );
    }

    #[test]
    fn json_round_trips_and_merges() {
        let json = r#"{"translatables":[{"trId":"translation_password","translations":[{"language":"en","translation":"Password"},{"language":"fi","translation":"Salasana"}]}]}"#;
        let mut t = Translations::from_json(json).unwrap();
        assert_eq!(t.languages, ["en", "fi"]);
        assert_eq!(t.get("translation_password", "fi"), Some("Salasana"));
        let back = Translations::from_json(&t.to_json(None)).unwrap();
        assert_eq!(back, t);
        let mut other = Translations::default();
        other.languages.push("de".into());
        other.set("Hello", "de", "Hallo".into());
        t.merge(other);
        assert_eq!(t.languages, ["en", "fi", "de"]);
        assert_eq!(t.get("Hello", "de"), Some("Hallo"));
        let only: Translations =
            Translations::from_json(&t.to_json(Some(&["Hello".to_string()]))).unwrap();
        assert_eq!(only.entries.len(), 1);
    }

    #[test]
    fn previews_ts_files_and_tests() {
        let mut doc = SceneDocument::from_qml(FILE).unwrap().document;
        let mut t = Translations {
            languages: vec!["fi".into(), "de".into()],
            ..Default::default()
        };
        t.set("Hello", "fi", "Hei".into());
        t.set("Hello", "de", "Guten Tag allerseits".into());
        t.set("translation_password", "fi", "Salasana".into());

        // Preview: qsTr returns the translation.
        doc.set_globals(std::sync::Arc::new(t.globals(Some("fi"))));
        let title = doc.find_by_name("title").unwrap().id;
        let eval = Evaluator::new(&doc, None);
        assert_eq!(eval.text(title, "text").as_deref(), Some("Hei"));

        let ts = t.ts_file("fi", &[("Screen01".into(), translatables(&doc))]);
        assert!(ts.contains("<TS version=\"2.1\" language=\"fi\">"));
        assert!(ts.contains("<source>Hello</source>\n        <translation>Hei</translation>"));
        assert!(ts.contains("<message id=\"translation_password\">"));
        let de = t.ts_file("de", &[("Screen01".into(), translatables(&doc))]);
        assert!(de.contains("<translation type=\"unfinished\"></translation>"));

        // "Guten Tag allerseits" at 20 px is wider than 60; the password lacks German.
        let results = t.test(&doc, &scene::eval::ApproximateMeasure);
        assert_eq!(results[0].1, TestResult::Exceeds);
        assert_eq!(results[1].1, TestResult::Missing);
        t.set("Hello", "de", "Hallo".into());
        t.set("Hello", "fi", "Hei".into());
        let results = t.test(&doc, &scene::eval::ApproximateMeasure);
        assert_eq!(results[0].1, TestResult::Success);
        let report = report_json(&doc, &results);
        assert!(report.contains("\"errorType\": \"Missing\""), "{report}");
        assert!(report.contains("\"component\": \"password\""));
    }

    #[test]
    fn languages_are_added_and_removed() {
        let mut t = Translations::default();
        assert!(t.add_language("fi"));
        assert!(t.add_language("pt_BR"));
        assert!(!t.add_language("fi"));
        assert!(!t.add_language("no way"));
        t.set("Hello", "fi", "Hei".into());
        t.set("Hello", "pt_BR", "Olá".into());
        t.remove_language("fi");
        assert_eq!(t.languages, ["pt_BR"]);
        assert_eq!(t.get("Hello", "fi"), None);
        t.remove_language("pt_BR");
        assert!(t.entries.is_empty());
    }

    #[test]
    fn project_scene_files_skip_generated() {
        let dir = std::env::temp_dir().join(format!("tr-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        std::fs::create_dir_all(dir.join("Generated/DesignSystem")).unwrap();
        std::fs::write(dir.join("content/App.qml"), FILE).unwrap();
        std::fs::write(dir.join("Main.qml"), FILE).unwrap();
        std::fs::write(dir.join("Generated/DesignSystem/Brand.qml"), FILE).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let files = project_scene_files(&dir);
        assert_eq!(files, [dir.join("Main.qml"), dir.join("content/App.qml")]);
        let t = Translations::load(&dir).unwrap();
        assert_eq!(t, Translations::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
