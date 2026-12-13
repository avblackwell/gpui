//! Project components: QML files whose name is a type, such as `Header.qml`, used as items
//! in the other files of their folder. An instance of one is an item of type `Header`
//! with the properties of the component's root type, whose defaults are the values the
//! component file sets.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::{
    diagnostics, ConnectionTarget, Item, ItemId, Op, PropValue, SceneDocument, Subtree, TypeInfo,
    TypeRegistry,
};

/// The module of a project component. Files in the same folder need no import.
pub const LOCAL_MODULE: &str = "";

/// The library group project components are listed under.
pub const GROUP: &str = "My Components";

/// Properties that place an instance in its parent. They stay on the instance when a
/// component is created from an item, and the component file leaves them out.
fn is_placement(name: &str) -> bool {
    matches!(name, "x" | "y" | "z") || name.starts_with("anchors.") || name.starts_with("Layout.")
}

/// A `'static` copy of `name`, kept once per distinct name. Type names are `'static`, and
/// a project only has so many components.
pub fn intern(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(found) = names.get(name) {
        return found;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(leaked);
    leaked
}

/// Whether `name` can be a component's type and file name: a capital letter, then letters,
/// digits and underscores.
pub fn is_component_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `info` is a project component rather than a built-in type.
pub fn is_component(info: &TypeInfo) -> bool {
    info.module == LOCAL_MODULE
}

/// The file component `type_name` is read from, in `dir`.
pub fn file_of(dir: &Path, type_name: &str) -> PathBuf {
    dir.join(format!("{type_name}.{}", crate::FILE_EXTENSION))
}

/// The type of component `name` defined by `file`: its root type's properties, with the
/// values the file sets on its root as defaults. Placement properties keep their usual
/// defaults, since where the component goes is up to each instance.
pub fn component_type(name: &str, file: &SceneDocument) -> TypeInfo {
    let root = file.item(file.root()).expect("documents have a root");
    let mut info = file
        .types()
        .get(&root.type_name)
        .or_else(|| file.types().get("Item"))
        .cloned()
        .expect("Item is built in");
    info.name = intern(name);
    info.module = LOCAL_MODULE;
    // Items dropped on an instance go next to it, as with controls.
    info.container = false;
    for spec in &mut info.props {
        if is_placement(spec.name) {
            continue;
        }
        if let Some(value) = root.props.get(spec.name) {
            if !matches!(value, PropValue::Binding(_)) {
                spec.default = value.clone();
            }
        }
    }
    info
}

/// `base` with the components of `dir` added: every `.qml` file there whose name is a
/// type. Components that use other components are read once those are known; files that
/// do not read are left out, and so is `skip`, the file that will use them: a component
/// cannot hold itself.
pub fn project_types(dir: &Path, base: &TypeRegistry, skip: Option<&str>) -> TypeRegistry {
    let mut types = base.clone();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return types;
    };
    let mut pending: Vec<(String, String)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == crate::FILE_EXTENSION))
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_string();
            if !is_component_name(&name) || base.get(&name).is_some() || skip == Some(&name) {
                return None;
            }
            Some((name, std::fs::read_to_string(&path).ok()?))
        })
        .collect();
    pending.sort();
    // Each pass reads the files whose root type is now known.
    loop {
        let shared = Arc::new(types.clone());
        let before = pending.len();
        pending.retain(|(name, text)| {
            match SceneDocument::from_qml_with_types(text, shared.clone()) {
                Ok(loaded) => {
                    types.register(component_type(name, &loaded.document));
                    false
                }
                Err(_) => true,
            }
        });
        if pending.is_empty() || pending.len() == before {
            return types;
        }
    }
}

/// The project components `types` knows, by name.
pub fn components(types: &TypeRegistry) -> Vec<&TypeInfo> {
    let mut found: Vec<&TypeInfo> = types.iter().filter(|info| is_component(info)).collect();
    found.sort_by_key(|info| info.name);
    found
}

impl SceneDocument {
    /// Adds `infos` to the types this document knows, replacing any of the same name. Not
    /// an edit: what the file says does not change.
    pub fn add_types(&mut self, infos: impl IntoIterator<Item = TypeInfo>) {
        let mut types = (*self.types).clone();
        for info in infos {
            types.register(info);
        }
        self.types = Arc::new(types);
    }
}

/// What creating a component from an item makes.
#[derive(Clone, Debug)]
pub struct Extraction {
    /// The component file's text.
    pub text: String,
    /// The new type, to register before applying `ops`.
    pub info: TypeInfo,
    /// Replace the item with an instance of the component, keeping its name and placement.
    pub ops: Vec<Op>,
    /// The instance. A new item, so the file writes it fresh rather than in the old
    /// item's layout.
    pub instance: ItemId,
}

/// Moves item `id` and its children into component `name`: the text of `name.qml`, and
/// the ops that put an instance in the item's place. Refused for the root, for non-visual
/// items, and when something outside the item points at what is inside it, since that
/// would stop working.
pub fn extract(doc: &SceneDocument, id: ItemId, name: &str) -> Result<Extraction, String> {
    let item = doc.item(id).ok_or("The item no longer exists.")?;
    if !is_component_name(name) {
        return Err(format!(
            "{name} cannot be a component name: start it with a capital letter and use only letters, digits and underscores."
        ));
    }
    if doc.types().get(name).is_some() {
        return Err(format!("There is already a type named {name}."));
    }
    let parent = item
        .parent
        .ok_or("The root item is the whole file already.")?;
    if !doc.types().get(&item.type_name).is_some_and(|i| i.visual) {
        return Err(format!("{} is not a visual item.", item.name));
    }
    let label = if item.name.is_empty() {
        item.type_name.to_string()
    } else {
        item.name.clone()
    };
    let inner: HashSet<ItemId> = doc
        .subtree_ids(id)
        .into_iter()
        .filter(|i| *i != id)
        .collect();
    let outside = |i: &ItemId| !inner.contains(i) && *i != id;
    if let Some(state) = doc
        .states()
        .iter()
        .find(|s| s.overrides.keys().any(|(target, _)| inner.contains(target)))
    {
        return Err(format!(
            "State {} changes items inside {label}. Move those changes first.",
            state.name
        ));
    }
    let animates_inner = doc.transitions().iter().any(|t| {
        t.animations
            .iter()
            .any(|a| a.target.is_some_and(|t| inner.contains(&t)))
    }) || doc
        .timelines()
        .iter()
        .any(|t| t.targets().any(|t| inner.contains(&t)));
    if animates_inner {
        return Err(format!("Animations change items inside {label}."));
    }
    for other in doc.items().filter(|i| outside(&i.id)) {
        let points_in = other
            .props
            .values()
            .any(|v| matches!(v, PropValue::ItemRef(t) if inner.contains(t)))
            || other
                .connections
                .iter()
                .any(|c| matches!(c.target, ConnectionTarget::Item(t) if inner.contains(&t)));
        if points_in {
            return Err(format!("{} refers to an item inside {label}.", other.name));
        }
    }

    // The component file: the item as its root, without its placement.
    let loaded = SceneDocument::from_qml_with_types(&doc.item_qml(id), doc.types_arc())
        .map_err(|err| format!("Could not write {name}: {err}"))?;
    let mut file = loaded.document;
    file.set_globals(doc.globals().clone());
    let root = file.root();
    let placement: Vec<(String, PropValue)> = item
        .props
        .iter()
        .filter(|(prop, _)| is_placement(prop))
        .map(|(prop, value)| (prop.clone(), value.clone()))
        .collect();
    let bindings: Vec<(String, String)> = doc
        .file_bindings(id)
        .into_iter()
        .filter(|(prop, _)| is_placement(prop))
        .collect();
    let mut strip: Vec<Op> = placement
        .iter()
        .filter(|(prop, _)| file.item(root).is_some_and(|r| r.props.contains_key(prop)))
        .map(|(prop, _)| Op::SetProp {
            id: root,
            state: None,
            prop: prop.clone(),
            value: None,
        })
        .collect();
    strip.extend(
        file.file_bindings(root)
            .into_iter()
            .filter(|(prop, _)| is_placement(prop))
            .map(|(prop, _)| Op::SetFileBinding {
                id: root,
                name: prop,
                value: None,
            }),
    );
    file.apply_all(strip)
        .map_err(|err| format!("Could not write {name}: {err}"))?;
    let unresolved: Vec<String> = diagnostics::check(&file)
        .into_iter()
        .filter(|d| d.severity == diagnostics::Severity::Error)
        .map(|d| d.message)
        .collect();
    if let Some(first) = unresolved.first() {
        return Err(format!(
            "{label} uses names from outside it, so it cannot stand alone: {first}"
        ));
    }
    let info = component_type(name, &file);

    // The instance: same name and placement, and the states' changes to those values.
    let mut instance = Item::new(info.name, item.name.clone());
    let instance_id = instance.id;
    instance.props = placement.into_iter().collect();
    instance.editor = item.editor;
    instance.annotation = item.annotation.clone();
    let overrides = doc
        .states()
        .iter()
        .flat_map(|state| {
            state
                .overrides
                .iter()
                .filter(|((target, prop), _)| *target == id && info.prop(prop).is_some())
                .map(|((_, prop), value)| (state.id, instance_id, prop.clone(), value.clone()))
        })
        .collect();
    let index = doc
        .item(parent)
        .and_then(|p| p.children.iter().position(|c| *c == id))
        .unwrap_or(0);
    let mut ops = vec![
        Op::RemoveItem { id },
        Op::InsertItem {
            subtree: Subtree {
                items: vec![instance],
                overrides,
            },
            parent,
            index,
        },
    ];
    ops.extend(
        bindings
            .into_iter()
            .map(|(prop, value)| Op::SetFileBinding {
                id: instance_id,
                name: prop,
                value: Some(value),
            }),
    );

    // Nothing outside may lose a name it reads.
    let mut after = doc.clone();
    after.add_types([info.clone()]);
    after
        .apply_all(ops.clone())
        .map_err(|err| format!("Could not replace {label}: {err}"))?;
    let errors = |d: &SceneDocument| {
        diagnostics::check(d)
            .into_iter()
            .filter(|d| d.severity == diagnostics::Severity::Error)
            .map(|d| d.message)
            .collect::<HashSet<_>>()
    };
    let before = errors(doc);
    if let Some(broken) = errors(&after).difference(&before).next() {
        return Err(format!(
            "Something outside {label} uses a name inside it: {broken}"
        ));
    }
    Ok(Extraction {
        text: file.to_qml(),
        info,
        ops,
        instance: instance_id,
    })
}

/// A name for a component made from `item` that `types` and `dir` do not use yet: its id
/// with a capital first letter, such as `Header` for `header`.
pub fn suggest_name(item: &Item, types: &TypeRegistry, dir: Option<&Path>) -> String {
    let source = if item.name.is_empty() {
        item.type_name.to_string()
    } else {
        item.name.clone()
    };
    let mut base: String = source
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    match base.chars().next() {
        Some(first) if first.is_ascii_lowercase() => {
            base.replace_range(..1, &first.to_ascii_uppercase().to_string())
        }
        Some(first) if first.is_ascii_uppercase() => {}
        _ => base.insert_str(0, "Component"),
    }
    let taken = |name: &str| {
        types.get(name).is_some() || dir.is_some_and(|dir| file_of(dir, name).exists())
    };
    if !taken(&base) {
        return base;
    }
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|name| !taken(name))
        .expect("some number is free")
}
