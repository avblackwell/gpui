//! Project components: QML files whose name is a type, such as `Header.qml`, used as items
//! in the other files of their folder. An instance of one is an item of type `Header`
//! with the properties of the component's root type, whose defaults are the values the
//! component file sets.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::{
    diagnostics, ConnectionTarget, Item, ItemId, Op, PropKind, PropSpec, PropValue, SceneDocument,
    Subtree, TypeInfo, TypeRegistry,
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
    // The root's own `property` declarations are the component's interface: instances
    // set them like any other property.
    let eval = crate::Evaluator::new(file, None);
    // A size the component binds, such as `width: implicitWidth` in Qt Design Studio's
    // custom controls, is what it works out to.
    let size = eval.geometry(root.id).size;
    for spec in &mut info.props {
        let len = match spec.name {
            "width" => size.x,
            "height" => size.y,
            _ => continue,
        };
        // An unsized root is as big as its content or implicit size, as instances are.
        if matches!(
            root.props.get(spec.name),
            Some(PropValue::Binding(_)) | None
        ) || file.file_binding(root.id, spec.name).is_some()
        {
            spec.default = PropValue::Number(len);
        }
    }
    for custom in &root.custom {
        if info.prop(&custom.name).is_some() {
            continue;
        }
        // `property alias title: label.text` is the property it stands for.
        if custom.type_name == "alias" {
            let Some((target, prop)) = alias_target(file, &custom.name) else {
                continue;
            };
            let Some(spec) = file.type_info(target).and_then(|t| t.prop(&prop)) else {
                continue;
            };
            let name = intern(&custom.name);
            let default = crate::eval::to_prop_value(spec.kind, eval.value(target, &prop))
                .unwrap_or_else(|| spec.default.clone());
            info.props.push(PropSpec {
                name,
                label: name,
                group: "Component",
                kind: spec.kind,
                default,
            });
            continue;
        }
        let kind = match custom.type_name.as_str() {
            "bool" => PropKind::Bool,
            "int" => PropKind::Int,
            "real" | "double" => PropKind::Number,
            "string" => PropKind::String,
            "color" => PropKind::Color,
            "url" => PropKind::Url,
            _ => continue,
        };
        let value = eval.value(root.id, &custom.name);
        let default = match (kind, value) {
            (PropKind::Bool, value) => PropValue::Bool(value.truthy()),
            (PropKind::Int, value) => PropValue::Int(value.to_number() as i64),
            (PropKind::Number, value) => PropValue::Number(value.to_number()),
            (PropKind::Color, value) => {
                PropValue::Color(value.to_color().unwrap_or(crate::Rgba::rgb(0)))
            }
            (PropKind::Url, value) => PropValue::Url(value.as_text().unwrap_or_default()),
            (_, value) => PropValue::String(value.as_text().unwrap_or_default()),
        };
        let name = intern(&custom.name);
        info.props.push(PropSpec {
            name,
            label: name,
            group: "Component",
            kind,
            default,
        });
    }
    info
}

/// What the root's `property alias name: target.prop` stands for in component `file`:
/// the item and its property, such as `label` and `text` (or `font.pixelSize`). Aliases
/// of whole items are left out.
pub fn alias_target(file: &SceneDocument, name: &str) -> Option<(ItemId, String)> {
    let root = file.item(file.root())?;
    let custom = root
        .custom
        .iter()
        .find(|c| c.name == name && c.type_name == "alias")?;
    let source = custom.value.as_ref()?.source.trim();
    let (target, prop) = source.split_once('.')?;
    let target = if target == root.name {
        root.id
    } else {
        file.find_by_name(target)?.id
    };
    Some((target, prop.to_string()))
}

/// `base` with the components of `dir` added: every `.qml` file there whose name is a
/// type. Components that use other components are read once those are known; files that
/// do not read are left out, and so is `skip`, the file that will use them: a component
/// cannot hold itself.
pub fn project_types(dir: &Path, base: &TypeRegistry, skip: Option<&str>) -> TypeRegistry {
    let mut types = base.clone();
    let Ok(entries) = crate::files::read_dir(dir) else {
        return types;
    };
    let pending: Vec<(String, String)> = entries
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == crate::FILE_EXTENSION))
        .filter_map(|path| {
            // `Form.ui.qml` is used as `Form`, as Qt does.
            let stem = path.file_stem()?.to_str()?;
            let name = stem.strip_suffix(".ui").unwrap_or(stem).to_string();
            if !is_component_name(&name) || base.get(&name).is_some() || skip == Some(&name) {
                return None;
            }
            Some((name, crate::files::read_to_string(&path).ok()?))
        })
        .collect();
    read_components(&mut types, pending, dir);
    types
}

/// Registers the components `pending` holds as `(Name, file text)`. Each pass reads the
/// files whose root type is now known. A file whose root draws nothing, such as a
/// `QtObject`, is recorded as a component that draws nothing.
fn read_components(types: &mut TypeRegistry, mut pending: Vec<(String, String)>, dir: &Path) {
    pending.sort();
    pending.dedup_by(|a, b| a.0 == b.0);
    if pending.is_empty() {
        return;
    }
    let globals = project_singletons(dir);
    let mut ordered = true;
    loop {
        let shared = Arc::new(types.clone());
        let before = pending.len();
        // A file that uses another waiting component reads after it, so its instances
        // of it are items with their size, not kept text. Files that use each other
        // read together.
        let names: Vec<String> = pending.iter().map(|(name, _)| name.clone()).collect();
        let waits = |name: &str, text: &str| {
            names
                .iter()
                .any(|other| other != name && uses_type(text, other))
        };
        let any_ready = ordered && pending.iter().any(|(name, text)| !waits(name, text));
        pending.retain(|(name, text)| {
            if any_ready && waits(name, text) {
                return true;
            }
            match SceneDocument::from_qml_with_types(text, shared.clone()) {
                // A component that is a popup, such as `UrlPopup.qml` with a `Popup`
                // root, is hidden until opened like any popup: kept as code where used.
                Ok(loaded) if is_popup_root(&loaded.document) => {
                    types.mark_non_visual(name);
                    false
                }
                Ok(mut loaded) => {
                    loaded.document.set_globals(globals.clone());
                    types.register(component_type(name, &loaded.document));
                    types.set_source(name, text);
                    false
                }
                Err(crate::qml::LoadError::UnsupportedRoot(root))
                    if crate::diagnostics::is_non_visual(&root) || shared.is_non_visual(&root) =>
                {
                    types.mark_non_visual(name);
                    false
                }
                Err(_) => true,
            }
        });
        if pending.is_empty() {
            return;
        }
        if pending.len() == before {
            // What waits on a file that does not read is read anyway, once.
            if !any_ready {
                return;
            }
            ordered = false;
        }
    }
}

/// Whether `doc`'s root is a popup, such as a `Dialog`.
pub(crate) fn is_popup_root(doc: &SceneDocument) -> bool {
    doc.item(doc.root())
        .is_some_and(|root| crate::controls::is_popup(&root.type_name))
}

/// Whether QML `text` makes an object of type `name`: `Name {`, or `Name` followed by its
/// brace on a later line.
fn uses_type(text: &str, name: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(name).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let starts = !before.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
        starts && text[at + name.len()..].trim_start().starts_with('{')
    })
}

/// The folder of the project `dir` belongs to: the nearest of it and its parents (up to
/// four) holding a `.qmlproject` file, else the nearest whose CMakeLists.txt starts a
/// CMake `project(...)`, so modules in sibling folders are found, or `dir` itself.
pub fn project_root(dir: &Path) -> PathBuf {
    let qmlproject = dir.ancestors().take(5).find(|d| {
        crate::files::read_dir(d).is_ok_and(|entries| {
            entries
                .iter()
                .any(|e| e.extension().is_some_and(|x| x == "qmlproject"))
        })
    });
    let cmake = || {
        dir.ancestors().take(5).find(|d| {
            crate::files::read_to_string(&d.join("CMakeLists.txt")).is_ok_and(|text| {
                text.lines().any(|line| {
                    line.trim_start()
                        .to_ascii_lowercase()
                        .starts_with("project(")
                })
            })
        })
    };
    qmlproject.or_else(cmake).unwrap_or(dir).to_path_buf()
}

/// The values of the singletons the project's modules list, such as `Constants.width`,
/// so a component sized by them has its size. Read without running any code.
pub fn project_singletons(dir: &Path) -> Arc<std::collections::HashMap<String, PropValue>> {
    let root = project_root(dir);
    let mut files: Vec<(String, String)> = Vec::new();
    let mut stack = vec![(root, 0)];
    while let Some((folder, depth)) = stack.pop() {
        let Ok(entries) = crate::files::read_dir(&folder) else {
            continue;
        };
        for path in entries {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if crate::files::is_dir(&path) {
                if depth < 6 && !name.starts_with('.') && !name.starts_with("build") {
                    stack.push((path, depth + 1));
                }
            } else if name == "qmldir" {
                let text = crate::files::read_to_string(&path).unwrap_or_default();
                for (singleton, file) in crate::placeholder::qmldir_singletons(&text) {
                    if let Ok(data) = crate::files::read_to_string(&folder.join(file)) {
                        files.push((singleton, data));
                    }
                }
            }
        }
    }
    files.sort();
    // Twice, so a singleton can read another, such as `AppSettings.isDarkTheme`.
    let mut out = std::collections::HashMap::new();
    for _ in 0..2 {
        let outside = out.clone();
        for (singleton, text) in &files {
            let Some(values) = crate::placeholder::read_singleton_file(text, singleton, &outside)
            else {
                continue;
            };
            for (prop, value) in values {
                out.insert(format!("{singleton}.{prop}"), value);
            }
        }
    }
    Arc::new(out)
}

/// The component types a `qmldir` lists, as `(Name, File.qml)`: lines like
/// `Header 1.0 Header.qml`. Singletons, internal types, plugins and the rest are left out.
pub fn qmldir_types(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (name, file) = match words.as_slice() {
                [name, _, file] | [name, file] => (*name, *file),
                _ => return None,
            };
            (is_component_name(name) && file.ends_with(".qml"))
                .then(|| (name.to_string(), file.to_string()))
        })
        .collect()
}

/// The module a `qmldir` declares with its `module` line.
pub fn qmldir_module(text: &str) -> Option<&str> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()? == "module").then(|| words.next())?
    })
}

/// The QML modules of the project `dir` belongs to: each `qmldir` under the project's
/// folder, by the module it declares, with the component files it lists. Qt Design Studio
/// keeps a project's own components in such a module, imported by name.
pub fn project_modules(dir: &Path) -> Vec<(String, Vec<(String, PathBuf)>)> {
    let root = project_root(dir);
    let mut out = Vec::new();
    let mut stack = vec![(root, 0)];
    while let Some((folder, depth)) = stack.pop() {
        let Ok(entries) = crate::files::read_dir(&folder) else {
            continue;
        };
        for path in entries {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if crate::files::is_dir(&path) {
                if depth < 6 && !name.starts_with('.') && !name.starts_with("build") {
                    stack.push((path, depth + 1));
                }
            } else if name == "CMakeLists.txt" && !crate::files::is_file(&folder.join("qmldir")) {
                // A CMake project's module has its qmldir generated at build time.
                let Some(module) = crate::files::read_to_string(&path)
                    .ok()
                    .and_then(|text| cmake_module_uri(&text))
                else {
                    continue;
                };
                let text = crate::files::read_to_string(&path).unwrap_or_default();
                let listed: Vec<(String, PathBuf)> = cmake_qml_files(&text)
                    .into_iter()
                    .filter_map(|file| {
                        let name = Path::new(&file).file_name()?.to_str()?;
                        let name = name.strip_suffix(".qml")?;
                        let name = name.strip_suffix(".ui").unwrap_or(name);
                        let path = folder.join(&file);
                        (is_component_name(name) && crate::files::is_file(&path))
                            .then(|| (name.to_string(), path))
                    })
                    .collect();
                // The folder's own files too, for lists built in CMake variables.
                let mut files = listed;
                files.extend(folder_components(&folder));
                files.sort_by(|a, b| a.0.cmp(&b.0));
                files.dedup_by(|a, b| a.0 == b.0);
                out.push((module, files));
            } else if name == "qmldir" {
                let Ok(text) = crate::files::read_to_string(&path) else {
                    continue;
                };
                let Some(module) = qmldir_module(&text) else {
                    continue;
                };
                let types = qmldir_types(&text)
                    .into_iter()
                    .map(|(name, file)| (name, folder.join(file)))
                    .filter(|(_, file)| crate::files::is_file(file))
                    .collect();
                out.push((module.to_string(), types));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The `URI` of a `qt_add_qml_module(...)` (or `qt6_add_qml_module`) call in a
/// CMakeLists.txt, if it has one.
pub fn cmake_module_uri(text: &str) -> Option<String> {
    let call = text.find("add_qml_module(")?;
    let args = &text[call..];
    let args = &args[..args.find(')').unwrap_or(args.len())];
    let mut words = args
        .split(|c: char| c.is_whitespace() || c == '(')
        .filter(|w| !w.is_empty() && !w.starts_with('#'));
    words.find(|w| *w == "URI")?;
    let uri = words.next()?.trim_matches('"');
    (!uri.is_empty() && !uri.contains('$')).then(|| uri.to_string())
}

/// The `.qml` files a `qt_add_qml_module(...)` call lists under `QML_FILES`, as paths
/// from its folder, such as `components/Navbar.ui.qml`.
pub fn cmake_qml_files(text: &str) -> Vec<String> {
    let Some(call) = text.find("add_qml_module(") else {
        return Vec::new();
    };
    let args = &text[call..];
    let args = &args[..args.find(')').unwrap_or(args.len())];
    args.split(|c: char| c.is_whitespace() || c == '(')
        .map(|w| w.trim_matches('"'))
        .skip_while(|w| *w != "QML_FILES")
        .skip(1)
        .take_while(|w| !w.chars().all(|c| c.is_ascii_uppercase() || c == '_') || w.is_empty())
        .filter(|w| w.ends_with(".qml") && !w.contains('$'))
        .map(str::to_string)
        .collect()
}

/// The components a folder's `.qml` and `.ui.qml` files define, by name.
fn folder_components(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = crate::files::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|path| {
            let file = path.file_name()?.to_str()?;
            let name = file.strip_suffix(".qml")?;
            let name = name.strip_suffix(".ui").unwrap_or(name);
            is_component_name(name).then(|| (name.to_string(), path.clone()))
        })
        .collect();
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// The file component `name` is read from, as a file in `dir` sees it: a file of that name
/// beside it, or a component that one of the project's modules lists.
pub fn locate(dir: &Path, name: &str) -> Option<PathBuf> {
    let own = file_of(dir, name);
    if crate::files::is_file(&own) {
        return Some(own);
    }
    let form = dir.join(format!("{name}.ui.{}", crate::FILE_EXTENSION));
    if crate::files::is_file(&form) {
        return Some(form);
    }
    project_modules(dir)
        .into_iter()
        .flat_map(|(_, types)| types)
        .find(|(type_name, _)| type_name == name)
        .map(|(_, file)| file)
}

/// The types file `path` can use: `base`, the components in its folder, and the
/// components of the project modules it imports, such as `import MyProject`.
pub fn file_types(path: &Path, base: &TypeRegistry) -> TypeRegistry {
    let Some(dir) = path.parent() else {
        return base.clone();
    };
    let stem = path.file_name().and_then(|s| s.to_str()).map(|name| {
        name.trim_end_matches(".qml")
            .trim_end_matches(".ui")
            .to_string()
    });
    let mut types = project_types(dir, base, stem.as_deref());
    let text = crate::files::read_to_string(path).unwrap_or_default();
    let imports: Vec<&str> = crate::qml::header_imports(&text).collect();
    // `import "content"`: the components of a folder, by its path from this file.
    let folders: Vec<(String, PathBuf)> = crate::qml::directory_imports(&text)
        .into_iter()
        .flat_map(|folder| folder_components(&dir.join(folder)))
        .collect();
    // The module the file belongs to lists the components it can use without an import,
    // such as `content/Display.qml` in the qmldir beside `Main.qml`.
    let pending: Vec<(String, String)> = project_modules(dir)
        .into_iter()
        .filter(|(module, files)| {
            imports.contains(&module.as_str()) || files.iter().any(|(_, file)| file == path)
        })
        .flat_map(|(_, files)| files)
        .chain(folders)
        .filter(|(name, file)| {
            types.get(name).is_none() && file.as_path() != path && stem.as_deref() != Some(name)
        })
        .filter_map(|(name, file)| Some((name, crate::files::read_to_string(&file).ok()?)))
        .collect();
    read_components(&mut types, pending, dir);
    types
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

/// The state a running file shows: the first of the root's states whose `when` holds,
/// as `eval` sees it. The editor shows a component's instances this way.
pub fn running_state(eval: &crate::Evaluator) -> Option<crate::StateId> {
    let doc = eval.document();
    doc.states()
        .iter()
        .filter(|s| s.group.is_none())
        .find(|s| {
            s.when
                .as_ref()
                .is_some_and(|when| eval.eval(doc.root(), &when.source).truthy())
        })
        .map(|s| s.id)
}

/// Extract Component, the reverse of [`extract`]: the ops that replace instance `id` with
/// the contents of its component's file, `text`. The new item keeps the instance's name,
/// placement, the values it sets, its children and the states' changes to it. Ids inside
/// the component that the document already uses are renamed. Refused for a component with
/// states or animations of its own, which only a file's root holds here.
pub fn inline_instance(
    doc: &SceneDocument,
    id: ItemId,
    text: &str,
) -> Result<(Vec<Op>, ItemId), String> {
    let item = doc.item(id).ok_or("The item no longer exists.")?;
    let parent = item.parent.ok_or("The root item is not an instance.")?;
    let label = if item.name.is_empty() {
        item.type_name.to_string()
    } else {
        item.name.clone()
    };
    let parsed = SceneDocument::from_qml_with_types(text, doc.types_arc())
        .map_err(|err| format!("Could not read {}: {err}", item.type_name))?
        .document;
    if !parsed.states().is_empty()
        || !parsed.transitions().is_empty()
        || !parsed.timelines().is_empty()
    {
        return Err(format!(
            "{} has states or animations of its own, which stay in its file.",
            item.type_name
        ));
    }
    let animated = doc
        .transitions()
        .iter()
        .any(|t| t.animations.iter().any(|a| a.target == Some(id)))
        || doc.timelines().iter().any(|t| t.targets().any(|t| t == id));
    if animated {
        return Err(format!("Animations change {label}; remove them first."));
    }
    let mut fragment = doc
        .read_fragment(text)
        .map_err(|err| format!("Could not read {}: {err}", item.type_name))?;
    if fragment.subtrees.len() != 1 {
        return Err(format!("{} does not hold one root item.", item.type_name));
    }
    let mut subtree = fragment.subtrees.remove(0);
    let root = subtree
        .root()
        .map(|r| r.id)
        .ok_or("The component is empty.")?;
    {
        let new_root = &mut subtree.items[0];
        // What the instance sets wins over the component's own values.
        for (prop, value) in &item.props {
            new_root.props.insert(prop.clone(), value.clone());
        }
        for custom in &item.custom {
            new_root.custom.retain(|c| c.name != custom.name);
            new_root.custom.push(custom.clone());
        }
        new_root
            .connections
            .extend(item.connections.iter().cloned());
        new_root.editor = item.editor;
        if item.annotation.is_some() {
            new_root.annotation = item.annotation.clone();
        }
    }
    // The states' changes to the instance now change the new item.
    for state in doc.states() {
        for ((target, prop), value) in &state.overrides {
            if *target == id {
                subtree
                    .overrides
                    .push((state.id, root, prop.clone(), value.clone()));
            }
        }
    }
    let index = doc.index_in_parent(id).unwrap_or(0);
    let mut ops: Vec<Op> = fragment
        .imports
        .into_iter()
        .map(|module| Op::AddImport { module })
        .collect();
    ops.push(Op::InsertItem {
        subtree,
        parent,
        index,
    });
    let instance_bindings = doc.file_bindings(id);
    let mut bindings: Vec<(ItemId, String, String)> = fragment
        .bindings
        .into_iter()
        .filter(|(target, name, _)| {
            *target != root || !instance_bindings.iter().any(|(n, _)| n == name)
        })
        .collect();
    bindings.extend(
        instance_bindings
            .into_iter()
            .map(|(name, value)| (root, name, value)),
    );
    ops.extend(
        bindings
            .into_iter()
            .map(|(target, name, value)| Op::SetFileBinding {
                id: target,
                name,
                value: Some(value),
            }),
    );
    // The instance's own children move into the new item, after the component's.
    let existing = doc
        .read_fragment(text)
        .ok()
        .and_then(|f| f.subtrees.into_iter().next())
        .and_then(|s| s.root().map(|r| r.children.len()))
        .unwrap_or(0);
    for (offset, child) in item.children.iter().enumerate() {
        ops.push(Op::MoveItem {
            id: *child,
            new_parent: root,
            index: existing + offset,
        });
    }
    // What pointed at the instance points at the new item.
    for other in doc.items() {
        for (prop, value) in &other.props {
            if *value == PropValue::ItemRef(id) {
                ops.push(Op::SetProp {
                    id: other.id,
                    state: None,
                    prop: prop.clone(),
                    value: Some(PropValue::ItemRef(root)),
                });
            }
        }
    }
    ops.push(Op::RemoveItem { id });
    if !item.name.is_empty() {
        ops.push(Op::RenameItem {
            id: root,
            name: item.name.clone(),
        });
    }
    let mut after = doc.clone();
    after
        .apply_all(ops.clone())
        .map_err(|err| format!("Could not extract {label}: {err}"))?;
    Ok((ops, root))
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
        types.get(name).is_some()
            || dir.is_some_and(|dir| crate::files::is_file(&file_of(dir, name)))
    };
    if !taken(&base) {
        return base;
    }
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|name| !taken(name))
        .expect("some number is free")
}
