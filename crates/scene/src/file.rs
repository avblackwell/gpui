//! Saving and loading scenes as RON, the editor's source of truth on disk.
//!
//! The file mirrors the model: items keyed by their stable id, each listing its type,
//! name, the properties it sets and its children, plus the named states. Only set values
//! are written; everything else falls back to the type default. Keys are sorted and every
//! item is its own block, so files diff and merge cleanly in git.
//!
//! ```ron
//! Scene(
//!     version: 1,
//!     root: "6f1c…",
//!     items: {
//!         "6f1c…": Item(
//!             type: "Rectangle",
//!             name: "screen01",
//!             props: {
//!                 "color": Color("#eaeaea"),
//!                 "width": Number(480.0),
//!             },
//!             children: ["a2b4…"],
//!         ),
//!         …
//!     },
//!     states: [
//!         State(
//!             id: "91d0…",
//!             name: "pressed",
//!             overrides: [("a2b4…", "opacity", Number(0.7))],
//!         ),
//!     ],
//! )
//! ```
//!
//! Loading validates everything the ops would (known types and properties, value kinds,
//! unique valid names, a single tree) by building the document through ops, so a loaded
//! document is always one the editor could have made.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Expr, Item, ItemId, Op, OpError, PropValue, Rect, Rgba, SceneDocument, State, StateId, Subtree,
    TypeRegistry, Vec2,
};

/// The format version this build writes. Files with a newer version are rejected rather
/// than half-read.
pub const FORMAT_VERSION: u32 = 1;

/// The extension scene files are saved with, without the leading dot.
pub const FILE_EXTENSION: &str = "scene.ron";

#[derive(Serialize, Deserialize)]
#[serde(rename = "Scene", deny_unknown_fields)]
struct SceneFile {
    version: u32,
    root: String,
    items: BTreeMap<String, ItemFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    states: Vec<StateFile>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "Item", deny_unknown_fields)]
struct ItemFile {
    #[serde(rename = "type")]
    type_name: String,
    name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    props: BTreeMap<String, ValueFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    children: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "State", deny_unknown_fields)]
struct StateFile {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    when: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    overrides: Vec<(String, String, ValueFile)>,
}

/// A property value on disk. Values are tagged with their kind, so a file reads without
/// the type registry and an unknown property is reported rather than guessed at.
#[derive(Serialize, Deserialize)]
enum ValueFile {
    Number(f64),
    Int(i64),
    Bool(bool),
    String(String),
    /// `#rrggbb` or `#aarrggbb`.
    Color(String),
    Point(f64, f64),
    Size(f64, f64),
    /// x, y, width, height.
    Rect(f64, f64, f64, f64),
    Enum(String),
    Url(String),
    ItemRef(String),
    Binding(String),
}

impl From<&PropValue> for ValueFile {
    fn from(value: &PropValue) -> Self {
        match value {
            PropValue::Number(n) => ValueFile::Number(*n),
            PropValue::Int(n) => ValueFile::Int(*n),
            PropValue::Bool(b) => ValueFile::Bool(*b),
            PropValue::String(s) => ValueFile::String(s.clone()),
            PropValue::Color(c) => ValueFile::Color(c.to_hex()),
            PropValue::Point(v) => ValueFile::Point(v.x, v.y),
            PropValue::Size(v) => ValueFile::Size(v.x, v.y),
            PropValue::Rect(r) => ValueFile::Rect(r.origin.x, r.origin.y, r.size.x, r.size.y),
            PropValue::Enum(s) => ValueFile::Enum(s.clone()),
            PropValue::Url(s) => ValueFile::Url(s.clone()),
            PropValue::ItemRef(id) => ValueFile::ItemRef(id.to_string()),
            PropValue::Binding(expr) => ValueFile::Binding(expr.source.clone()),
        }
    }
}

impl ValueFile {
    fn into_value(self) -> Result<PropValue, LoadError> {
        Ok(match self {
            ValueFile::Number(n) => PropValue::Number(n),
            ValueFile::Int(n) => PropValue::Int(n),
            ValueFile::Bool(b) => PropValue::Bool(b),
            ValueFile::String(s) => PropValue::String(s),
            ValueFile::Color(hex) => {
                PropValue::Color(Rgba::from_hex(&hex).ok_or(LoadError::InvalidColor(hex))?)
            }
            ValueFile::Point(x, y) => PropValue::Point(Vec2 { x, y }),
            ValueFile::Size(x, y) => PropValue::Size(Vec2 { x, y }),
            ValueFile::Rect(x, y, w, h) => PropValue::Rect(Rect {
                origin: Vec2 { x, y },
                size: Vec2 { x: w, y: h },
            }),
            ValueFile::Enum(s) => PropValue::Enum(s),
            ValueFile::Url(s) => PropValue::Url(s),
            ValueFile::ItemRef(id) => PropValue::ItemRef(ItemId::from_uuid(parse_id(&id)?)),
            ValueFile::Binding(source) => PropValue::Binding(Expr::new(source)),
        })
    }
}

/// Why a file could not be loaded.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// Not valid RON, or not shaped like a scene. Includes the line and column.
    Syntax(String),
    /// Written by a newer version of the editor.
    UnsupportedVersion(u32),
    InvalidId(String),
    InvalidColor(String),
    /// The root or a child id that has no entry in `items`.
    MissingItem(String),
    /// An item listed as a child more than once, or as a child of itself.
    DuplicateChild(String),
    /// An item that is not reachable from the root.
    Orphan(String),
    /// A state override set twice for the same item and property.
    DuplicateOverride {
        state: String,
        prop: String,
    },
    /// The content breaks a model rule, such as an unknown property or a duplicate name.
    Invalid(OpError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Syntax(message) => write!(f, "not a valid scene file: {message}"),
            LoadError::UnsupportedVersion(version) => write!(
                f,
                "the file is format version {version}, but this editor reads up to version \
                 {FORMAT_VERSION}; update the editor to open it"
            ),
            LoadError::InvalidId(id) => write!(f, "\"{id}\" is not a valid id"),
            LoadError::InvalidColor(hex) => write!(f, "\"{hex}\" is not a valid color"),
            LoadError::MissingItem(id) => write!(f, "item {id} is referenced but not defined"),
            LoadError::DuplicateChild(id) => {
                write!(f, "item {id} appears more than once in the tree")
            }
            LoadError::Orphan(id) => write!(f, "item {id} is not part of the tree"),
            LoadError::DuplicateOverride { state, prop } => {
                write!(f, "state \"{state}\" overrides {prop} twice on one item")
            }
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

fn parse_id(text: &str) -> Result<Uuid, LoadError> {
    Uuid::parse_str(text).map_err(|_| LoadError::InvalidId(text.to_string()))
}

impl SceneDocument {
    /// The document as RON text. Deterministic: the same content always gives the same
    /// text, whatever order it was edited in.
    pub fn to_ron(&self) -> String {
        let items = self
            .items
            .values()
            .map(|item| {
                let file = ItemFile {
                    type_name: item.type_name.clone(),
                    name: item.name.clone(),
                    props: item
                        .props
                        .iter()
                        .map(|(prop, value)| (prop.clone(), value.into()))
                        .collect(),
                    children: item.children.iter().map(ItemId::to_string).collect(),
                };
                (item.id.to_string(), file)
            })
            .collect();
        let states = self
            .states
            .iter()
            .map(|state| StateFile {
                id: state.id.to_string(),
                name: state.name.clone(),
                when: state.when.as_ref().map(|expr| expr.source.clone()),
                overrides: state
                    .overrides
                    .iter()
                    .map(|((id, prop), value)| (id.to_string(), prop.clone(), value.into()))
                    .collect(),
            })
            .collect();
        let file = SceneFile {
            version: FORMAT_VERSION,
            root: self.root.to_string(),
            items,
            states,
        };
        let config = ron::ser::PrettyConfig::new()
            .struct_names(true)
            .indentor("    ");
        let mut text = ron::ser::to_string_pretty(&file, config)
            .expect("scene files contain only serializable values");
        text.push('\n');
        text
    }

    /// Reads a document written by [`SceneDocument::to_ron`], with the built-in types.
    pub fn from_ron(text: &str) -> Result<Self, LoadError> {
        Self::from_ron_with_types(text, Arc::new(TypeRegistry::builtin()))
    }

    /// Reads a document, resolving item types in `types`.
    pub fn from_ron_with_types(text: &str, types: Arc<TypeRegistry>) -> Result<Self, LoadError> {
        let file: SceneFile =
            ron::from_str(text).map_err(|err| LoadError::Syntax(err.to_string()))?;
        if file.version > FORMAT_VERSION {
            return Err(LoadError::UnsupportedVersion(file.version));
        }
        let SceneFile {
            root,
            mut items,
            states,
            ..
        } = file;

        // Check the tree shape first: every item reachable from the root exactly once.
        let mut order = Vec::with_capacity(items.len());
        let mut seen = HashSet::new();
        let mut stack = vec![(root.clone(), None::<ItemId>)];
        while let Some((key, parent)) = stack.pop() {
            if !items.contains_key(&key) {
                return Err(LoadError::MissingItem(key));
            }
            if !seen.insert(key.clone()) {
                return Err(LoadError::DuplicateChild(key));
            }
            let id = ItemId::from_uuid(parse_id(&key)?);
            stack.extend(
                items[&key]
                    .children
                    .iter()
                    .rev()
                    .map(|child| (child.clone(), Some(id))),
            );
            order.push((key, id, parent));
        }
        if let Some(orphan) = items.keys().find(|key| !seen.contains(*key)) {
            return Err(LoadError::Orphan(orphan.clone()));
        }

        // Then build the document through ops, which validate types, properties, value
        // kinds and names. Parents come before children, and siblings in order, so each
        // child is appended at the end of its parent's list.
        let mut doc = None::<SceneDocument>;
        for (key, id, parent) in order {
            let file = items.remove(&key).expect("checked above");
            let mut item = Item {
                id,
                type_name: file.type_name,
                name: file.name,
                parent: None,
                children: Vec::new(),
                props: BTreeMap::new(),
            };
            let props = file
                .props
                .into_iter()
                .map(|(prop, value)| Ok((prop, value.into_value()?)))
                .collect::<Result<BTreeMap<_, _>, LoadError>>()?;
            match (&mut doc, parent) {
                (None, _) => {
                    if types.get(&item.type_name).is_none() {
                        return Err(OpError::UnknownType(item.type_name).into());
                    }
                    if !crate::document::is_valid_name(&item.name) {
                        return Err(OpError::InvalidName(item.name).into());
                    }
                    let mut root = SceneDocument::with_types(types.clone(), item);
                    for (prop, value) in props {
                        root.apply(Op::SetProp {
                            id,
                            state: None,
                            prop,
                            value: Some(value),
                        })?;
                    }
                    doc = Some(root);
                }
                (Some(doc), Some(parent)) => {
                    item.props = props;
                    let index = doc.item(parent).map_or(0, |p| p.children.len());
                    doc.apply(Op::InsertItem {
                        subtree: Subtree::single(item),
                        parent,
                        index,
                    })?;
                }
                (Some(_), None) => unreachable!("only the root has no parent"),
            }
        }
        let mut doc = doc.expect("the root was inserted");

        for (index, file) in states.into_iter().enumerate() {
            let mut state = State {
                id: StateId::from_uuid(parse_id(&file.id)?),
                name: file.name,
                when: file.when.map(Expr::new),
                overrides: BTreeMap::new(),
            };
            for (item, prop, value) in file.overrides {
                let key = (ItemId::from_uuid(parse_id(&item)?), prop);
                if state.overrides.contains_key(&key) {
                    return Err(LoadError::DuplicateOverride {
                        state: state.name,
                        prop: key.1,
                    });
                }
                state.overrides.insert(key, value.into_value()?);
            }
            doc.apply(Op::AddState { state, index })?;
        }
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn sample_round_trips() {
        let doc = sample::screen01();
        let text = doc.to_ron();
        let loaded = SceneDocument::from_ron(&text).unwrap();
        assert_eq!(loaded, doc);
        assert_eq!(loaded.to_ron(), text, "saving is deterministic");
        assert_eq!(loaded.revision(), 0);
    }

    #[test]
    fn every_value_kind_round_trips() {
        let root_item = Item::new("Item", "root");
        let root = root_item.id;
        // The built-in types have no Point, Size, Rect or ItemRef properties, so register
        // a type that has one of each.
        let mut types = TypeRegistry::builtin();
        let mut info = types.get("Item").unwrap().clone();
        info.name = "Everything";
        use crate::{PropKind, PropSpec};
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
            .with_prop("width", PropValue::Binding(Expr::new("parent.width / 2")));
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
            .with_prop("source", PropValue::Url("images/a b.png".into()));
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

        let loaded = SceneDocument::from_ron_with_types(&doc.to_ron(), types).unwrap();
        assert_eq!(loaded, doc);
    }

    #[test]
    fn written_file_is_readable() {
        let text = sample::screen01().to_ron();
        assert!(text.starts_with("Scene(\n    version: 1,\n"), "{text}");
        assert!(text.contains("\"color\": Color(\"#41cd52\")"), "{text}");
        // Unset properties are not written.
        assert!(!text.contains("\"clip\""));
    }

    fn sample_text() -> String {
        sample::screen01().to_ron()
    }

    fn root_key(text: &str) -> String {
        let start = text.find("root: \"").unwrap() + 7;
        text[start..start + 36].to_string()
    }

    #[test]
    fn rejects_bad_files() {
        let text = sample_text();
        let root = root_key(&text);

        assert!(matches!(
            SceneDocument::from_ron("not a scene"),
            Err(LoadError::Syntax(_))
        ));
        assert_eq!(
            SceneDocument::from_ron(&text.replacen("version: 1", "version: 2", 1)),
            Err(LoadError::UnsupportedVersion(2))
        );
        assert!(matches!(
            SceneDocument::from_ron(&text.replacen("\"Text\"", "\"Txet\"", 1)),
            Err(LoadError::Invalid(OpError::UnknownType(name))) if name == "Txet"
        ));
        assert!(matches!(
            SceneDocument::from_ron(&text.replacen(
                "\"color\": Color(\"#41cd52\")",
                "\"colour\": Color(\"#41cd52\")",
                1
            )),
            Err(LoadError::Invalid(OpError::UnknownProp { prop, .. })) if prop == "colour"
        ));
        assert!(matches!(
            SceneDocument::from_ron(&text.replacen("Color(\"#41cd52\")", "Number(3.0)", 1)),
            Err(LoadError::Invalid(OpError::WrongKind { .. }))
        ));
        assert_eq!(
            SceneDocument::from_ron(&text.replacen("#41cd52", "green", 1)),
            Err(LoadError::InvalidColor("green".into()))
        );
        assert!(matches!(
            SceneDocument::from_ron(&text.replacen("name: \"footer\"", "name: \"title\"", 1)),
            Err(LoadError::Invalid(OpError::DuplicateName(name))) if name == "title"
        ));
        assert_eq!(
            SceneDocument::from_ron(&text.replacen(&format!("root: \"{root}\""), "root: \"x\"", 1)),
            Err(LoadError::MissingItem("x".into()))
        );
    }

    #[test]
    fn rejects_broken_trees() {
        // A root, a child listed twice, and an item nobody lists.
        let a = "00000000-0000-0000-0000-00000000000a";
        let b = "00000000-0000-0000-0000-00000000000b";
        let c = "00000000-0000-0000-0000-00000000000c";
        let scene = |root_children: &str, extra: &str| {
            format!(
                r#"Scene(version: 1, root: "{a}", items: {{
                    "{a}": (type: "Item", name: "root", children: [{root_children}]),
                    "{b}": (type: "Item", name: "b"),
                    {extra}
                }})"#
            )
        };
        assert!(SceneDocument::from_ron(&scene(&format!("\"{b}\""), "")).is_ok());
        assert_eq!(
            SceneDocument::from_ron(&scene(&format!("\"{b}\", \"{b}\""), "")),
            Err(LoadError::DuplicateChild(b.into()))
        );
        assert_eq!(
            SceneDocument::from_ron(&scene(&format!("\"{a}\""), "")),
            Err(LoadError::DuplicateChild(a.into()))
        );
        assert_eq!(
            SceneDocument::from_ron(&scene(
                &format!("\"{b}\""),
                &format!("\"{c}\": (type: \"Item\", name: \"c\"),")
            )),
            Err(LoadError::Orphan(c.into()))
        );
        assert_eq!(
            SceneDocument::from_ron(&scene("\"nope\"", "")),
            Err(LoadError::MissingItem("nope".into()))
        );
    }

    #[test]
    fn rejects_duplicate_overrides() {
        let a = "00000000-0000-0000-0000-00000000000a";
        let s = "00000000-0000-0000-0000-0000000000ff";
        let text = format!(
            r#"Scene(version: 1, root: "{a}",
                items: {{ "{a}": (type: "Item", name: "root") }},
                states: [(id: "{s}", name: "s", overrides: [
                    ("{a}", "x", Number(1.0)),
                    ("{a}", "x", Number(2.0)),
                ])])"#
        );
        assert_eq!(
            SceneDocument::from_ron(&text),
            Err(LoadError::DuplicateOverride {
                state: "s".into(),
                prop: "x".into()
            })
        );
    }
}
