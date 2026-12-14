//! QML, the editor's file format.
//!
//! [`SceneDocument::from_qml`] reads a `.qml` file into the model and
//! [`SceneDocument::to_qml`] writes it back. The model interprets a subset: objects of
//! registered types become items, `id` becomes the item's name, literals on known
//! properties become typed values and any other expression on a known property becomes a
//! [`Binding`](crate::PropValue::Binding). The root's `states`, `state` and `transitions`
//! become the document's states, default state and transitions.
//!
//! Everything else (imports, comments, unknown properties, handlers, functions, objects
//! of unregistered types) is kept as source text. Each item remembers the
//! order of its members as read, so saving writes them back in place: a file in the
//! editor's formatting saves unchanged, and an edit changes only the lines it touches.
//!
//! Item ids are derived from QML ids ([`ItemId::from_qml_id`]), so the same file always
//! loads with the same ids.

mod connections;
mod designer;
mod effects;
mod fragment;
mod merge;
mod modules;
mod popups;
mod read;
pub(crate) mod syntax;
mod timeline;
mod write;

pub use fragment::{Fragment, SEVERAL_ITEMS};
pub use modules::{RemoveModuleError, OFFERED_MODULES};
pub(crate) use write::INDENT;

use crate::list_model::ListElement;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::eval::Gradient;
use crate::{
    Connection, ConnectionId, CustomProperty, Expr, ItemId, OpError, PropName, PropValue,
    SceneDocument, StateId, Timeline, TimelineId, Transition, TransitionId, TypeRegistry,
};

/// The extension scene files are saved with, without the leading dot. Qt Design Studio's
/// `.ui.qml` files open too.
pub const FILE_EXTENSION: &str = "qml";

/// A loaded document and what could not be loaded as editable content.
#[derive(Debug)]
pub struct Loaded {
    pub document: SceneDocument,
    /// Parts of the file kept as text that the user may expect to edit, such as states
    /// using `AnchorChanges`. Saving still writes them back.
    pub warnings: Vec<String>,
    /// Where each item's object starts in the text read (the byte offset of its type
    /// name), for jumping from an item to its code.
    pub offsets: HashMap<ItemId, usize>,
}

/// Why a file could not be loaded.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// Not valid QML. Line and column are 1-based.
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
    /// The root object is not a type the editor knows, such as `Window` or a custom
    /// component.
    UnsupportedRoot(String),
    /// The content breaks a model rule, such as an invalid or duplicate id.
    Invalid(OpError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Syntax {
                line,
                column,
                message,
            } => write!(f, "line {line}, column {column}: {message}"),
            LoadError::UnsupportedRoot(type_name) => write!(
                f,
                "the root object is a {type_name}, which the editor cannot open yet"
            ),
            LoadError::Invalid(err) => write!(f, "invalid scene: {err}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<OpError> for LoadError {
    fn from(err: OpError) -> Self {
        LoadError::Invalid(err)
    }
}

/// What a loaded file looked like beyond the model, so saving can write it back. Set when
/// loading; only [`Op::SetHeader`](crate::Op::SetHeader) changes it afterwards.
#[derive(Clone, Debug, Default)]
pub(crate) struct QmlSource {
    /// Imports, pragmas and comments before the root object. `None` for new documents.
    pub header: Option<String>,
    /// Everything after the root object, such as Qt Design Studio's Designer block.
    pub footer: Option<String>,
    pub items: HashMap<ItemId, ItemLayout>,
    /// The root's `state` member as read, written back as it was while the default state
    /// is unchanged.
    pub default_state: Option<DefaultStateSource>,
    /// The root's `state` is a binding or names an unknown state, so it was kept as text
    /// and the default state cannot be changed without writing it twice.
    pub default_state_preserved: bool,
    /// Each transition as read with its source text and column. A transition still equal
    /// to what was read is written back as that text.
    pub transitions: HashMap<TransitionId, (Transition, String, usize)>,
    /// The file wrote `transitions: Transition { ... }` rather than a list.
    pub single_transition: bool,
    /// Each timeline as read with its source text and column. A timeline still equal to
    /// what was read is written back as that text.
    pub timelines: HashMap<TimelineId, (Timeline, String, usize)>,
    /// Each of the root's states as read: its text, column, and the text the editor would
    /// write for it. While the editor would still write the same, the state is written back
    /// as it was read, blank lines and order included.
    pub states: HashMap<crate::StateId, (String, usize, String)>,
    /// Whether the root's one state was written `states: State { ... }`, without a list.
    pub single_state: bool,
    /// Objects not in the editor's style (`Label { text: "Hi" }` on one line, or with
    /// members on the brace lines): their text and column, and what the editor would
    /// write for them. While it would still write the same, the line is kept.
    pub compact: HashMap<ItemId, read::Kept>,
    /// The file's inline components, `component Name: Type { ... }`, as name and body.
    pub inline_components: Vec<(String, String)>,
    /// Each connection as read with its source text and column, written back as that text
    /// while it is unchanged.
    pub connections: HashMap<ConnectionId, (Connection, String, usize)>,
}

#[derive(Clone, Debug)]
pub(crate) struct DefaultStateSource {
    pub state: Option<StateId>,
    pub text: String,
    pub column: usize,
}

/// An item's members in file order. Entries for properties or children that no longer
/// exist are skipped when writing.
#[derive(Clone, Debug, Default)]
pub(crate) struct ItemLayout {
    pub entries: Vec<Entry>,
    /// The generated name of an item that had no `id` in the file. It is not written
    /// unless the item is renamed or something refers to it.
    pub implicit_name: Option<String>,
    /// Bindings on properties the model does not know (`anchors.fill`, `Layout.fillWidth`),
    /// as read and as changed by [`Op::SetFileBinding`](crate::Op::SetFileBinding). The
    /// canvas evaluates them.
    pub extras: BTreeMap<PropName, Expr>,
    /// The `gradient` of a Rectangle.
    pub gradient: Option<Gradient>,
    /// A PathView's `path`, when it is one the model reads.
    pub view_path: Option<crate::view_path::ViewPath>,
    /// A ListModel's elements: as now, and as read from the file.
    pub elements: Option<Vec<ListElement>>,
    pub elements_read: Vec<ListElement>,
    /// A view's `delegate` object as source text, its first line at column 0.
    pub delegate: Option<String>,
    /// An ApplicationWindow's or Page's `header`, `footer` and `menuBar` objects as source
    /// text, by property name.
    pub slots: Vec<(String, String)>,
    /// Members written together (`x: 1; y: 2`, `font { bold: true }`): their text, column
    /// and what the editor would write for them. While it would still write the same, the
    /// text is kept.
    pub runs: Vec<read::Kept>,
    /// A view's inline `model: ListModel { ... }`, kept as text and shown on the canvas.
    pub inline_model: Option<Vec<ListElement>>,
}

#[derive(Clone, Debug)]
pub(crate) enum Entry {
    Blank,
    /// Where the entries of members written together start and end; see
    /// [`ItemLayout::runs`].
    RunStart,
    RunEnd(usize),
    /// Source text the model does not interpret, and the column it started at.
    Text {
        text: String,
        column: usize,
    },
    Id,
    /// A known property, with its value as read. While the value is unchanged, `raw` is
    /// written back as it was. Its continuation lines are relative to the member's start.
    Prop {
        name: PropName,
        value: PropValue,
        raw: String,
        trailing: String,
    },
    /// The place of a child item. Children fill these places in model order.
    Child,
    /// The place of the root's `states`.
    States,
    /// The place of the root's `state`: the default state.
    DefaultState,
    /// The place of the root's `transitions`.
    Transitions,
    /// The place of one of the root's `Timeline` objects.
    Timeline(TimelineId),
    /// A `property` declaration as read, with its text and column.
    Custom {
        name: String,
        read: CustomProperty,
        text: String,
        column: usize,
    },
    /// The place of a `Connections` object.
    Connection(ConnectionId),
    /// A `DesignEffect` object, as read and with its text.
    Effect {
        read: crate::DesignEffect,
        text: String,
        column: usize,
    },
    /// A PathView's `path: Path { ... }`, as read and with its text.
    ViewPath {
        read: crate::view_path::ViewPath,
        text: String,
        column: usize,
    },
    /// A Rectangle's `gradient: Gradient { ... }`, as read and with its text.
    Gradient {
        read: crate::eval::Gradient,
        text: String,
        column: usize,
    },
    /// One `ListElement` of a ListModel, with its text.
    Element {
        text: String,
        column: usize,
    },
    /// A view's `model: ListModel { ... }`, as read and with its whole text.
    InlineModel {
        read: Vec<ListElement>,
        text: String,
        column: usize,
    },
    /// A view's `delegate: Type { ... }`, as read and with its whole text.
    Delegate {
        read: String,
        text: String,
        column: usize,
    },
    /// A binding kept as text, with its expression and its whole text as read. While the
    /// expression is unchanged the text is written back as it was.
    Extra {
        name: PropName,
        read: String,
        text: String,
        column: usize,
    },
}

impl SceneDocument {
    /// The binding of a property the model does not know, such as `anchors.fill` or a
    /// custom `property`. Change it with [`Op::SetFileBinding`](crate::Op::SetFileBinding).
    pub fn file_binding(&self, id: ItemId, name: &str) -> Option<&Expr> {
        if let Some(property) = self.custom_property(id, name) {
            return property.value.as_ref();
        }
        self.qml.items.get(&id)?.extras.get(name)
    }

    /// Every binding of a property the model does not know, such as `anchors.fill`, with
    /// its source text.
    pub fn file_bindings(&self, id: ItemId) -> Vec<(String, String)> {
        self.qml.items.get(&id).map_or_else(Vec::new, |layout| {
            layout
                .extras
                .iter()
                .map(|(name, expr)| (name.clone(), expr.source.clone()))
                .collect()
        })
    }

    /// The code an item runs, read from the members the model keeps as text: its
    /// `function`s, `signal` declarations, signal handlers (`onClicked: ...`,
    /// `Component.onCompleted: ...`, `onWidthChanged: ...`) and `Timer`s. The file is not
    /// changed: these members are still written back exactly as read.
    pub fn item_script(&self, id: ItemId) -> crate::placeholder::ScriptObject {
        let mut out = crate::placeholder::ScriptObject::default();
        let Some(layout) = self.qml.items.get(&id) else {
            return out;
        };
        let members: Vec<&str> = layout
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Text { text, .. } => Some(text.as_str()),
                Entry::Extra { name, text, .. }
                    if crate::logic::signal_of(name.rsplit('.').next().unwrap_or(name))
                        .is_some() =>
                {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect();
        let read = |members: &[&str], out: &mut crate::placeholder::ScriptObject| {
            let text = format!("QtObject {{\n{}\n}}\n", members.join("\n"));
            match syntax::parse(&text) {
                Ok(file) => {
                    crate::placeholder::script_object(&file.root, out);
                    true
                }
                Err(_) => false,
            }
        };
        // One member that does not read (a stray comment end, say) leaves the others.
        if !read(&members, &mut out) {
            for member in &members {
                read(std::slice::from_ref(member), &mut out);
            }
        }
        out
    }

    /// The type names of child objects kept as text because the model does not know
    /// their type, such as `Gizmo { ... }`.
    pub fn kept_objects(&self, id: ItemId) -> Vec<String> {
        let Some(layout) = self.qml.items.get(&id) else {
            return Vec::new();
        };
        layout
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Text { text, .. } => {
                    let end = text
                        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                        .unwrap_or(text.len());
                    let name = &text[..end];
                    let object = name
                        .rsplit('.')
                        .next()?
                        .starts_with(|c: char| c.is_ascii_uppercase())
                        && text[end..].trim_start().starts_with('{');
                    object.then(|| name.to_string())
                }
                _ => None,
            })
            .collect()
    }

    /// Whether the file set any property starting with `prefix`, such as `anchors.`.
    pub fn has_file_bindings(&self, id: ItemId, prefix: &str) -> bool {
        self.qml.items.get(&id).is_some_and(|layout| {
            layout
                .extras
                .range(prefix.to_string()..)
                .next()
                .is_some_and(|(name, _)| name.starts_with(prefix))
        })
    }

    /// The Rectangle `gradient` read from the file, if any.
    pub fn file_gradient(&self, id: ItemId) -> Option<&Gradient> {
        self.qml.items.get(&id)?.gradient.as_ref()
    }

    /// A PathView's path, when the model reads it (see [`crate::view_path`]).
    pub fn view_path(&self, id: ItemId) -> Option<&crate::view_path::ViewPath> {
        self.qml.items.get(&id)?.view_path.as_ref()
    }

    /// The elements of a ListModel item, or of a view's inline `model: ListModel { ... }`.
    /// `None` for other items and for views without an inline model.
    pub fn list_elements(&self, id: ItemId) -> Option<&[ListElement]> {
        let layout = self.qml.items.get(&id);
        if self.item(id)?.type_name == crate::list_model::LIST_MODEL {
            return Some(layout.and_then(|l| l.elements.as_deref()).unwrap_or(&[]));
        }
        layout?.inline_model.as_deref()
    }

    /// A view's `delegate` object as QML source, if it has one.
    pub fn delegate(&self, id: ItemId) -> Option<&str> {
        self.qml.items.get(&id)?.delegate.as_deref()
    }

    /// A view's inline `model: ListModel { ... }` elements, if it has one.
    pub fn inline_model(&self, id: ItemId) -> Option<&[ListElement]> {
        self.qml.items.get(&id)?.inline_model.as_deref()
    }

    /// Inline component `name` (`component Badge: Rectangle { ... }`) as a document of its
    /// own, with this file's imports, types and values from outside the file.
    pub fn inline_component(&self, name: &str) -> Option<SceneDocument> {
        let (_, body) = self.qml.inline_components.iter().find(|(n, _)| n == name)?;
        let header = self.qml.header.as_deref().unwrap_or(write::DEFAULT_HEADER);
        let text = format!("{header}{body}\n");
        let mut doc = Self::from_qml_with_types(&text, self.types_arc())
            .ok()?
            .document;
        doc.set_globals(self.globals().clone());
        doc.share_inline_components(self);
        Some(doc)
    }

    /// Lets a document made from part of `from` use `from`'s inline components.
    fn share_inline_components(&mut self, from: &SceneDocument) {
        if from.qml.inline_components.is_empty() {
            return;
        }
        let mut qml = (*self.qml).clone();
        for (name, body) in &from.qml.inline_components {
            if !qml.inline_components.iter().any(|(n, _)| n == name) {
                qml.inline_components.push((name.clone(), body.clone()));
            }
        }
        self.qml = Arc::new(qml);
    }

    /// A view's delegate as a document of its own, with this file's imports and types and
    /// its values from outside the file. `None` without a delegate or if it does not read.
    pub fn delegate_document(&self, id: ItemId) -> Option<SceneDocument> {
        self.part_document(self.delegate(id)?)
    }

    /// The file's `Component { id: name; Item { ... } }` objects, as the name and the QML
    /// source of the object each makes.
    pub fn components(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for layout in self.qml.items.values() {
            for entry in &layout.entries {
                if let Entry::Text { text, .. } = entry {
                    if let Some(found) = component_object(text) {
                        out.push(found);
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// What the file's `Component { id: name ... }` makes, as a document of its own.
    pub fn component_document(&self, name: &str) -> Option<SceneDocument> {
        let (_, source) = self.components().into_iter().find(|(n, _)| n == name)?;
        self.part_document(&source)
    }

    /// An ApplicationWindow's or Page's `header`, `footer` or `menuBar` object, if it has
    /// one, as QML source.
    pub fn slot(&self, id: ItemId, name: &str) -> Option<&str> {
        let layout = self.qml.items.get(&id)?;
        layout
            .slots
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, text)| text.as_str())
    }

    /// An ApplicationWindow's or Page's `header`, `footer` or `menuBar` object as a
    /// document of its own, like [`Self::delegate_document`]. See
    /// [`crate::Evaluator::bar_document`] for one that sees the file's named items.
    pub fn slot_document(&self, id: ItemId, name: &str) -> Option<SceneDocument> {
        self.part_document(self.slot(id, name)?)
    }

    /// `source`, an object from inside this file, as a document of its own with this
    /// file's imports, types, inline components and values from outside the file.
    fn part_document(&self, source: &str) -> Option<SceneDocument> {
        let mut text = self
            .qml
            .header
            .as_deref()
            .unwrap_or(write::DEFAULT_HEADER)
            .to_string();
        for module in &self.imports {
            text.push_str(&format!("import {module}\n"));
        }
        text.push('\n');
        text.push_str(source);
        text.push('\n');
        let mut doc = Self::from_qml_with_types(&text, self.types_arc())
            .ok()?
            .document;
        doc.set_globals(self.globals().clone());
        doc.share_inline_components(self);
        Some(doc)
    }

    /// The document as QML text. Deterministic: the same content and source layout always
    /// give the same text.
    pub fn to_qml(&self) -> String {
        write::write(self)
    }

    /// Item `id` and its children as the text of a QML file of their own, with this
    /// file's imports.
    pub fn item_qml(&self, id: ItemId) -> String {
        write::write_item(self, id)
    }

    /// Whether the default state can be changed. Not when the file sets the root's
    /// `state` to something the editor keeps as text, such as a binding.
    pub fn default_state_editable(&self) -> bool {
        !self.qml.default_state_preserved
    }

    /// Whether the document imports `module`, either in the file's header or through an
    /// [`Op::AddImport`](crate::Op::AddImport). New documents import `QtQuick` and
    /// `QtQuick.Controls`.
    pub fn has_import(&self, module: &str) -> bool {
        self.imports.iter().any(|m| m == module)
            || header_imports(self.qml.header.as_deref().unwrap_or(write::DEFAULT_HEADER))
                .any(|m| m == module)
    }

    /// Names that code the editor keeps as text declares: the ids of objects it does not
    /// know (`QtObject { id: internal }`, `TapHandler { id: tap }`) and functions and
    /// signals declared in items. Bindings may read them.
    pub fn kept_names(&self) -> HashSet<String> {
        let mut names = HashSet::new();
        for layout in self.qml.items.values() {
            for entry in &layout.entries {
                let text = match entry {
                    Entry::Text { text, .. } | Entry::Delegate { text, .. } => text,
                    _ => continue,
                };
                declared_names(text, &mut names);
            }
        }
        names
    }

    /// The file's `import "file.js" as Name` lines, as `(file, Name)`.
    pub fn script_imports(&self) -> Vec<(String, String)> {
        crate::placeholder::script_imports(self.qml.header.as_deref().unwrap_or(""))
    }

    /// Modules imported by edits since the file was read, in the order they are written.
    pub fn added_imports(&self) -> &[String] {
        &self.imports
    }

    /// Reads a QML file with the built-in types.
    pub fn from_qml(text: &str) -> Result<Loaded, LoadError> {
        Self::from_qml_with_types(text, Arc::new(TypeRegistry::builtin()))
    }

    /// Reads a QML file, resolving item types in `types`.
    pub fn from_qml_with_types(text: &str, types: Arc<TypeRegistry>) -> Result<Loaded, LoadError> {
        read::read(text, types)
    }
}

/// The text of a QML value for `value` on an item of type `type_name`. `names` gives the
/// QML id of referenced items.
pub(crate) fn format_value(
    type_name: &str,
    value: &PropValue,
    name_of: impl Fn(ItemId) -> Option<String>,
) -> String {
    match value {
        PropValue::Number(n) => format_number(*n),
        PropValue::Int(n) => n.to_string(),
        PropValue::Bool(b) => b.to_string(),
        PropValue::String(s) | PropValue::Url(s) => quote(s),
        PropValue::Color(c) => quote(&c.to_hex()),
        // Values such as `Qt.PointingHandCursor` carry their own qualifier.
        PropValue::Enum(name) if name.contains('.') => name.clone(),
        PropValue::Enum(name) => format!("{type_name}.{name}"),
        PropValue::Point(v) => format!("Qt.point({}, {})", format_number(v.x), format_number(v.y)),
        PropValue::Size(v) => format!("Qt.size({}, {})", format_number(v.x), format_number(v.y)),
        PropValue::Rect(r) => format!(
            "Qt.rect({}, {}, {}, {})",
            format_number(r.origin.x),
            format_number(r.origin.y),
            format_number(r.size.x),
            format_number(r.size.y)
        ),
        PropValue::ItemRef(id) => name_of(*id).unwrap_or_else(|| "null".into()),
        PropValue::Binding(expr) => expr.source.clone(),
    }
}

/// Exact: reading the text back gives the same number.
pub(crate) fn format_number(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Reads `raw` as a value of `kind`. Anything that is not a literal of that kind, such as
/// `parent.width / 2` or the color `"red"`, is kept as a binding.
pub(crate) fn parse_value(
    kind: crate::PropKind,
    raw: &str,
    id_of: impl Fn(&str) -> Option<ItemId>,
) -> PropValue {
    use crate::{PropKind as K, Rect, Rgba, Vec2};
    let raw = raw.trim();
    let value = match kind {
        K::Number => parse_number(raw).map(PropValue::Number),
        K::Int => raw.parse().ok().map(PropValue::Int),
        K::Bool => match raw {
            "true" => Some(PropValue::Bool(true)),
            "false" => Some(PropValue::Bool(false)),
            _ => None,
        },
        K::String => unquote(raw).map(PropValue::String),
        K::Url => unquote(raw).map(PropValue::Url),
        K::Color => unquote(raw)
            .and_then(|text| Rgba::from_hex(&text))
            .map(PropValue::Color),
        K::Enum(names) if names.contains(&raw) => Some(PropValue::Enum(raw.into())),
        K::Enum(names) => raw.rsplit_once('.').and_then(|(qualifier, name)| {
            let qualifier_ok = !qualifier.is_empty()
                && qualifier
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
            (qualifier_ok && names.contains(&name)).then(|| PropValue::Enum(name.into()))
        }),
        K::Point => {
            call_numbers(raw, "Qt.point", 2).map(|n| PropValue::Point(Vec2 { x: n[0], y: n[1] }))
        }
        K::Size => {
            call_numbers(raw, "Qt.size", 2).map(|n| PropValue::Size(Vec2 { x: n[0], y: n[1] }))
        }
        K::Rect => call_numbers(raw, "Qt.rect", 4).map(|n| {
            PropValue::Rect(Rect {
                origin: Vec2 { x: n[0], y: n[1] },
                size: Vec2 { x: n[2], y: n[3] },
            })
        }),
        K::ItemRef => id_of(raw).map(PropValue::ItemRef),
    };
    value.unwrap_or_else(|| PropValue::Binding(crate::Expr::new(raw)))
}

fn parse_number(raw: &str) -> Option<f64> {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    let plain = digits.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && digits.chars().any(|c| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'));
    if !plain {
        return None;
    }
    raw.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// `Qt.point(1, 2)` and friends, with plain number arguments.
fn call_numbers(raw: &str, function: &str, count: usize) -> Option<Vec<f64>> {
    let args = raw.strip_prefix(function)?.trim_start();
    let args = args.strip_prefix('(')?.strip_suffix(')')?;
    let numbers: Vec<f64> = args
        .split(',')
        .map(|arg| parse_number(arg.trim()))
        .collect::<Option<_>>()?;
    (numbers.len() == count).then_some(numbers)
}

/// A JavaScript string literal for `text`.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of `raw` if it is exactly one JavaScript string literal.
pub(crate) fn unquote(raw: &str) -> Option<String> {
    let quote = raw.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut chars = raw[1..].chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            c if c == quote => return chars.as_str().is_empty().then_some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'v' => out.push('\u{b}'),
                '0' => out.push('\0'),
                '\n' => {}
                'x' => {
                    let hex: String = chars.by_ref().take(2).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                'u' => {
                    let rest = chars.as_str();
                    let (hex, len) = if let Some(braced) = rest.strip_prefix('{') {
                        let end = braced.find('}')?;
                        (&braced[..end], end + 2)
                    } else {
                        (rest.get(..4)?, 4)
                    };
                    out.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
                    chars = rest[len..].chars();
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

/// The modules a header imports, such as `QtQuick` for `import QtQuick 2.15`. Directory and
/// JavaScript imports (quoted) are skipped, and so are lines inside block comments.
pub(crate) fn header_imports(header: &str) -> impl Iterator<Item = &str> {
    let mut in_comment = false;
    header.lines().filter_map(move |line| {
        let line = line.trim();
        if in_comment {
            in_comment = !line.contains("*/");
            return None;
        }
        if line.starts_with("/*") && !line.contains("*/") {
            in_comment = true;
            return None;
        }
        let rest = line.strip_prefix("import")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let module = rest.split_whitespace().next()?;
        let module = module.trim_end_matches(';');
        (!module.starts_with('"')).then_some(module)
    })
}

/// The folders a file's header imports without a qualifier, such as `import "content"`.
pub(crate) fn directory_imports(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("import") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some((folder, after)) = rest.split_once('"') else {
            continue;
        };
        let qualified = after.trim().starts_with("as");
        if !qualified && !folder.ends_with(".js") && !folder.ends_with(".mjs") {
            out.push(folder.to_string());
        }
        // The header ends at the root object.
        if line.ends_with('{') {
            break;
        }
    }
    out
}

/// `Component { id: name; Type { ... } }` as `(name, "Type { ... }")`.
fn component_object(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("Component")?.trim_start();
    let body = rest.strip_prefix('{')?.trim_end().strip_suffix('}')?;
    let mut name = None;
    let mut object = String::new();
    let mut depth = 0usize;
    for line in body.lines() {
        let trimmed = line.trim();
        if depth == 0 && name.is_none() {
            // `id: name`, alone or before other members on the line.
            if let Some(after) = trimmed
                .strip_prefix("id:")
                .or_else(|| trimmed.strip_prefix("id :"))
            {
                let (id, more) = after
                    .trim_start()
                    .split_once(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or((after.trim(), ""));
                name = Some(id.to_string());
                let more = more.trim_start_matches(';').trim();
                if !more.is_empty() {
                    object.push_str(more);
                    object.push('\n');
                }
                continue;
            }
        }
        depth += line.matches('{').count();
        depth = depth.saturating_sub(line.matches('}').count());
        object.push_str(line);
        object.push('\n');
    }
    let object = object.trim();
    (!object.is_empty())
        .then(|| (name.unwrap_or_default(), object.to_string()))
        .filter(|(name, _)| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Expr, PropKind, Rgba};

    #[test]
    fn strings_round_trip() {
        for text in [
            "",
            "plain",
            "quote \" and\nnewline",
            "tab\tback\\slash",
            "\u{1}é😀",
        ] {
            assert_eq!(unquote(&quote(text)).as_deref(), Some(text), "{text:?}");
        }
        assert_eq!(unquote("'single \\'q\\''").as_deref(), Some("single 'q'"));
        assert_eq!(
            unquote("\"\\u0041\\u{1F600}\\x42\"").as_deref(),
            Some("A😀B")
        );
        assert_eq!(unquote("\"a\" + \"b\""), None);
        assert_eq!(unquote("qsTr(\"a\")"), None);
    }

    #[test]
    fn literals_parse_and_others_bind() {
        let none = |_: &str| None;
        let parse = |kind, raw| parse_value(kind, raw, none);
        assert_eq!(parse(PropKind::Number, "-12.5"), PropValue::Number(-12.5));
        assert_eq!(parse(PropKind::Number, "1e3"), PropValue::Number(1000.));
        assert_eq!(
            parse(PropKind::Number, "Infinity"),
            PropValue::Binding(Expr::new("Infinity"))
        );
        assert_eq!(
            parse(PropKind::Number, "parent.width / 2"),
            PropValue::Binding(Expr::new("parent.width / 2"))
        );
        assert_eq!(
            parse(PropKind::Color, "\"#41CD52\""),
            PropValue::Color(Rgba::rgb(0x41cd52))
        );
        assert_eq!(
            parse(PropKind::Color, "\"red\""),
            PropValue::Binding(Expr::new("\"red\""))
        );
        assert_eq!(
            parse(
                PropKind::Enum(&["AlignLeft", "AlignRight"]),
                "Text.AlignRight"
            ),
            PropValue::Enum("AlignRight".into())
        );
        assert_eq!(
            parse(PropKind::Point, "Qt.point(1, -2.5)"),
            PropValue::Point(crate::Vec2 { x: 1., y: -2.5 })
        );
    }

    #[test]
    fn numbers_are_exact() {
        for n in [0., -3., 0.1 + 0.2, 1e-7, 123456.789, 1e20] {
            assert_eq!(parse_number(&format_number(n)), Some(n), "{n}");
        }
        assert_eq!(format_number(480.), "480");
        assert_eq!(format_number(0.5), "0.5");
    }
}

/// The `id: name`, `function name(` and `signal name` declarations in QML `text`.
fn declared_names(text: &str, out: &mut HashSet<String>) {
    let ident = |rest: &str| -> Option<String> {
        let rest = rest.trim_start();
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        name.starts_with(|c: char| c.is_alphabetic() || c == '_')
            .then(|| name.to_string())
    };
    let bytes = text.as_bytes();
    for keyword in ["id", "function", "signal"] {
        let mut from = 0;
        while let Some(found) = text[from..].find(keyword) {
            let at = from + found;
            from = at + keyword.len();
            // A whole word.
            let before = at.checked_sub(1).map(|i| bytes[i] as char);
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            let rest = &text[from..];
            let rest = if keyword == "id" {
                match rest.trim_start().strip_prefix(':') {
                    Some(rest) => rest,
                    None => continue,
                }
            } else if rest.starts_with(|c: char| c.is_whitespace()) {
                rest
            } else {
                continue;
            };
            out.extend(ident(rest));
        }
    }
}
