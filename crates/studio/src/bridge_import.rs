//! Design tool import: reads what Qt Bridge exports from Figma, Photoshop, Sketch, Adobe XD
//! and Illustrator (a `.qtbridge` package, or its `.metadata` file next to its assets) and
//! writes a QML file per component layer, copying the images into the project's `assets`
//! folder. Importing again merges by layer UUID: imported values are updated, layers gone
//! from the design are removed, and what was added in the editor stays. No GPUI
//! dependency, so it is tested directly.
//!
//! The metadata format is described in "Qt Bridge Metadata Format" on qt.io.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use scene::components;
use scene::{Item, Op, PropValue, Rgba, SceneDocument, Subtree, TypeRegistry};
use serde::{Deserialize, Serialize};

/// Suffix of the key an instance of a component layer is remembered by.
const INSTANCE: &str = "@instance";

/// The file that remembers which layer became which item, in the project folder.
pub const ID_MAP: &str = ".qtbridge-import.json";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    #[serde(default)]
    pub plugin_info: PluginInfo,
    #[serde(default)]
    pub document_info: DocumentInfo,
    #[serde(default)]
    pub artboards: Vec<Layer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    #[serde(default)]
    pub application_name: Option<String>,
    /// `parent` (the default) or `global`.
    #[serde(default)]
    pub coordinate_system_scheme: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DocumentInfo {
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub layer_index: i64,
    pub metadata: LayerMetadata,
    #[serde(default)]
    pub children: Vec<Layer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerMetadata {
    #[serde(default)]
    pub qml_id: String,
    #[serde(default)]
    pub uuid: String,
    /// `component`, `child`, `merged` or `skip`.
    #[serde(default)]
    pub export_type: String,
    #[serde(default)]
    pub qml_visible: Option<bool>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub asset_data: Option<AssetData>,
    #[serde(default)]
    pub text_details: Option<TextDetails>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetData {
    pub asset_path: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDetails {
    #[serde(default)]
    pub font_size: f64,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default)]
    pub text_color: Option<String>,
    #[serde(default)]
    pub horizontal_alignment: Option<String>,
    #[serde(default)]
    pub vertical_alignment: Option<String>,
    #[serde(default)]
    pub contents: Option<String>,
    #[serde(default)]
    pub multiline: Option<bool>,
}

/// A design export: its metadata and the asset files it names, by their path in the
/// export without a leading slash.
#[derive(Debug)]
pub struct Package {
    pub metadata: Metadata,
    pub assets: HashMap<String, Vec<u8>>,
}

fn asset_key(path: &str) -> String {
    path.trim_start_matches(['/', '\\']).replace('\\', "/")
}

/// Reads a `.qtbridge` package (a zip archive) or a metadata file whose assets sit next
/// to it.
pub fn read_package(path: &Path) -> Result<Package, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if bytes.starts_with(b"PK") {
        return read_zip(&bytes);
    }
    let metadata = parse(&bytes)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut assets = HashMap::new();
    for path in asset_paths(&metadata.artboards) {
        let key = asset_key(&path);
        if let Ok(data) = std::fs::read(dir.join(&key)) {
            assets.insert(key, data);
        }
    }
    Ok(Package { metadata, assets })
}

fn read_zip(bytes: &[u8]) -> Result<Package, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("Not a Qt Bridge package: {e}"))?;
    let mut metadata = None;
    let mut files = HashMap::new();
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        let name = asset_key(file.name());
        let mut data = Vec::new();
        file.read_to_end(&mut data).map_err(|e| e.to_string())?;
        if name.ends_with(".metadata") && metadata.is_none() {
            metadata = Some(parse(&data)?);
        } else {
            files.insert(name, data);
        }
    }
    let metadata = metadata.ok_or("The package has no .metadata file.")?;
    // Asset paths may or may not include the package's top folder.
    let mut assets = HashMap::new();
    for path in asset_paths(&metadata.artboards) {
        let key = asset_key(&path);
        let found = files.get(&key).or_else(|| {
            files
                .iter()
                .find(|(name, _)| name.ends_with(&format!("/{key}")))
                .map(|(_, data)| data)
        });
        if let Some(data) = found {
            assets.insert(key, data.clone());
        }
    }
    Ok(Package { metadata, assets })
}

pub fn parse(bytes: &[u8]) -> Result<Metadata, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("The design metadata does not read: {e}"))
}

fn asset_paths(layers: &[Layer]) -> Vec<String> {
    let mut out = Vec::new();
    for layer in layers {
        if let Some(asset) = &layer.metadata.asset_data {
            out.push(asset.asset_path.clone());
        }
        out.extend(asset_paths(&layer.children));
    }
    out
}

/// Which item each layer became, kept between imports.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct IdMap {
    /// By layer UUID.
    pub layers: BTreeMap<String, Placed>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Placed {
    /// The QML file, relative to the project folder.
    pub file: String,
    /// The item's QML id in it, or the empty string for the file's root.
    pub id: String,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// The design's name and the tool it came from, such as "Login (Figma)".
    pub source: String,
    /// The QML files written, artboards first.
    pub files: Vec<PathBuf>,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub assets: usize,
    /// Assets the metadata names that the package does not hold.
    pub missing_assets: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Imported {} as {} file{}: {} item{} added, {} updated, {} removed; {} asset{} copied.",
            self.source,
            self.files.len(),
            plural(self.files.len()),
            self.added,
            plural(self.added),
            self.updated,
            self.removed,
            self.assets,
            plural(self.assets),
        );
        if !self.missing_assets.is_empty() {
            text.push_str(&format!(
                " Missing from the package: {}.",
                self.missing_assets.join(", ")
            ));
        }
        text
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// A QML id from a layer's `qmlId` or name: letters, digits and underscores, starting
/// with a lowercase letter.
fn qml_id(raw: &str) -> String {
    let mut id: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    id = id.trim_matches('_').to_string();
    match id.chars().next() {
        None => "layer".into(),
        Some(c) if c.is_ascii_digit() => format!("layer_{id}"),
        Some(c) if c.is_ascii_uppercase() => {
            let mut out = c.to_ascii_lowercase().to_string();
            out.push_str(&id[1..]);
            out
        }
        _ => id,
    }
}

/// A component's type name from its id: `homeScreen` gives `HomeScreen`.
fn type_name(id: &str) -> String {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
        None => "Component".into(),
    }
}

fn layer_id(layer: &Layer) -> String {
    if layer.metadata.qml_id.trim().is_empty() {
        qml_id(&layer.name)
    } else {
        qml_id(&layer.metadata.qml_id)
    }
}

fn alignment(raw: &str, vertical: bool) -> Option<&'static str> {
    let lower = raw.to_ascii_lowercase();
    let name = lower.trim_start_matches("qt.").trim_start_matches("align");
    Some(match (name, vertical) {
        ("left", false) => "AlignLeft",
        ("center" | "hcenter", false) => "AlignHCenter",
        ("right", false) => "AlignRight",
        ("justify", false) => "AlignJustify",
        ("top", true) => "AlignTop",
        ("center" | "vcenter", true) => "AlignVCenter",
        ("bottom", true) => "AlignBottom",
        _ => return None,
    })
}

/// One component to write: a top-level artboard or a nested layer exported as a
/// component.
struct Plan<'a> {
    layer: &'a Layer,
    /// The layer's absolute position, to make global coordinates relative.
    origin: (f64, f64),
    /// Whether it is an artboard rather than a layer inside one.
    top: bool,
}

struct Importer<'a> {
    project: &'a Path,
    package: &'a Package,
    global: bool,
    map: IdMap,
    /// Layer UUIDs this import placed, so the rest of the map can be pruned.
    seen: HashSet<String>,
    /// Asset path to the `source` the items use.
    sources: HashMap<String, String>,
    report: Report,
    types: TypeRegistry,
}

/// Imports `package` into the folder `project`, merging with an earlier import of the same
/// design. Returns what changed.
pub fn import(package: &Package, project: &Path) -> Result<Report, String> {
    if package.metadata.artboards.is_empty() {
        return Err("The design has no artboards to import.".into());
    }
    let map = std::fs::read(project.join(ID_MAP))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut importer = Importer {
        project,
        package,
        global: package
            .metadata
            .plugin_info
            .coordinate_system_scheme
            .as_deref()
            == Some("global"),
        map,
        seen: HashSet::new(),
        sources: HashMap::new(),
        report: Report::default(),
        types: components::project_types(project, &TypeRegistry::builtin(), None),
    };
    let info = &package.metadata;
    importer.report.source = match (&info.document_info.name, &info.plugin_info.application_name) {
        (name, Some(app)) if !name.is_empty() => format!("{name} ({app})"),
        (name, _) if !name.is_empty() => name.clone(),
        (_, Some(app)) => format!("the {app} design"),
        _ => "the design".into(),
    };
    importer.copy_assets()?;
    // Nested components first, so the files that use them know their types.
    let mut plans = Vec::new();
    for artboard in &package.metadata.artboards {
        if artboard.metadata.export_type == "skip" {
            continue;
        }
        collect_nested(
            artboard,
            (artboard.x, artboard.y),
            importer.global,
            &mut plans,
        );
        plans.push(Plan {
            layer: artboard,
            origin: (artboard.x, artboard.y),
            top: true,
        });
    }
    let (mut tops, mut nested) = (Vec::new(), Vec::new());
    for plan in &plans {
        let path = importer.write_component(plan)?;
        if plan.top {
            tops.push(path);
        } else {
            nested.push(path);
        }
    }
    // Artboards first in the report, in design order.
    tops.extend(nested);
    importer.report.files = tops;
    // Forget layers that are gone from files this import wrote.
    let files: HashSet<String> = importer
        .report
        .files
        .iter()
        .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
        .collect();
    let seen = importer.seen.clone();
    importer
        .map
        .layers
        .retain(|uuid, placed| seen.contains(uuid) || !files.contains(&placed.file));
    let text = serde_json::to_string_pretty(&importer.map).map_err(|e| e.to_string())?;
    std::fs::write(project.join(ID_MAP), text + "\n").map_err(|e| e.to_string())?;
    Ok(importer.report)
}

/// The nested component layers inside `layer`, innermost first.
fn collect_nested<'a>(layer: &'a Layer, origin: (f64, f64), global: bool, out: &mut Vec<Plan<'a>>) {
    for child in &layer.children {
        if child.metadata.export_type == "skip" || child.metadata.export_type == "merged" {
            continue;
        }
        let abs = if global {
            (child.x, child.y)
        } else {
            (origin.0 + child.x, origin.1 + child.y)
        };
        collect_nested(child, abs, global, out);
        if child.metadata.export_type == "component" {
            out.push(Plan {
                layer: child,
                origin: abs,
                top: false,
            });
        }
    }
}

impl Importer<'_> {
    fn copy_assets(&mut self) -> Result<(), String> {
        let dir = self.project.join("assets");
        let mut taken: HashSet<String> = HashSet::new();
        for path in asset_paths(&self.package.metadata.artboards) {
            let key = asset_key(&path);
            if self.sources.contains_key(&key) {
                continue;
            }
            let Some(data) = self.package.assets.get(&key) else {
                self.report.missing_assets.push(key);
                continue;
            };
            let file = Path::new(&key)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("asset.png")
                .to_string();
            // Two assets of the same name from different folders keep both.
            let mut name = file.clone();
            let mut n = 1;
            while !taken.insert(name.clone()) {
                let path = Path::new(&file);
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
                let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("png");
                name = format!("{stem}_{n}.{ext}");
                n += 1;
            }
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let target = dir.join(&name);
            if std::fs::read(&target).ok().as_deref() != Some(data.as_slice()) {
                std::fs::write(&target, data).map_err(|e| e.to_string())?;
                self.report.assets += 1;
            }
            self.sources.insert(key, format!("assets/{name}"));
        }
        Ok(())
    }

    /// The id a layer's item has: the one it was given before, if any.
    fn id_for(&self, key: &str, file: &str) -> Option<String> {
        self.map
            .layers
            .get(key)
            .filter(|placed| placed.file == file)
            .map(|placed| placed.id.clone())
    }

    fn file_for(&self, layer: &Layer) -> String {
        match self.map.layers.get(&layer.metadata.uuid) {
            Some(placed) if placed.id.is_empty() => placed.file.clone(),
            _ => format!("{}.{}", type_name(&layer_id(layer)), scene::FILE_EXTENSION),
        }
    }

    fn write_component(&mut self, plan: &Plan) -> Result<PathBuf, String> {
        let layer = plan.layer;
        let file = self.file_for(layer);
        let name = file
            .strip_suffix(&format!(".{}", scene::FILE_EXTENSION))
            .unwrap_or(&file)
            .to_string();
        let mut root = self.item_for(layer, "Item", layer_id(layer));
        root.props.remove("x");
        root.props.remove("y");
        let mut fresh = SceneDocument::with_types(Arc::new(self.types.clone()), root);
        let root_id = fresh.root();
        let mut uuids = vec![(layer.metadata.uuid.clone(), String::new())];
        self.add_children(&mut fresh, root_id, layer, plan.origin, &file, &mut uuids)?;

        let path = self.project.join(&file);
        let merged = match std::fs::read_to_string(&path) {
            Ok(text) => {
                let types =
                    components::project_types(self.project, &TypeRegistry::builtin(), Some(&name));
                let mut types = types;
                for info in components::components(&self.types) {
                    if info.name != name {
                        types.register(info.clone());
                    }
                }
                let old = SceneDocument::from_qml_with_types(&text, Arc::new(types))
                    .map_err(|e| format!("Could not read {file} to merge: {e}"))?
                    .document;
                self.merge(old, &fresh, &file)?
            }
            Err(_) => {
                self.report.added += fresh.items().count();
                fresh
            }
        };
        std::fs::write(&path, merged.to_qml())
            .map_err(|e| format!("Could not write {file}: {e}"))?;
        for (uuid, id) in uuids {
            if uuid.is_empty() {
                continue;
            }
            self.seen.insert(uuid.clone());
            self.map.layers.insert(
                uuid,
                Placed {
                    file: file.clone(),
                    id,
                },
            );
        }
        self.types
            .register(components::component_type(&name, &merged));
        Ok(path)
    }

    fn add_children(
        &mut self,
        doc: &mut SceneDocument,
        parent: scene::ItemId,
        layer: &Layer,
        origin: (f64, f64),
        file: &str,
        uuids: &mut Vec<(String, String)>,
    ) -> Result<(), String> {
        let mut children: Vec<&Layer> = layer
            .children
            .iter()
            .filter(|c| c.metadata.export_type != "skip")
            .collect();
        children.sort_by_key(|c| c.layer_index);
        for child in children {
            let mut placed = child.clone();
            if self.global {
                placed.x -= origin.0;
                placed.y -= origin.1;
            }
            let abs = (origin.0 + placed.x, origin.1 + placed.y);
            // A component layer is both its own file's root and an instance here.
            let component = child.metadata.export_type == "component";
            let key = if component {
                format!("{}{INSTANCE}", child.metadata.uuid)
            } else {
                child.metadata.uuid.clone()
            };
            let preferred = self.id_for(&key, file).unwrap_or_else(|| layer_id(child));
            let id = if doc.find_by_name(&preferred).is_some() {
                doc.unique_name(&preferred)
            } else {
                preferred
            };
            let item = if component {
                let type_name = self
                    .file_for(child)
                    .trim_end_matches(&format!(".{}", scene::FILE_EXTENSION))
                    .to_string();
                let mut item = Item::new(type_name.as_str(), id.clone());
                item.props.insert("x".into(), PropValue::Number(placed.x));
                item.props.insert("y".into(), PropValue::Number(placed.y));
                item
            } else {
                self.item_for(&placed, "", id.clone())
            };
            let item_id = item.id;
            let count = doc.item(parent).map_or(0, |p| p.children.len());
            doc.apply(Op::InsertItem {
                subtree: Subtree::single(item),
                parent,
                index: count,
            })
            .map_err(|e| format!("Could not import {}: {e}", child.name))?;
            uuids.push((key, id));
            if child.metadata.export_type == "child" || child.metadata.export_type.is_empty() {
                self.add_children(doc, item_id, &placed, abs, file, uuids)?;
            }
        }
        Ok(())
    }

    /// An item for `layer`: an Image for an asset, a Text for text, else `fallback` (or an
    /// Item).
    fn item_for(&self, layer: &Layer, fallback: &str, id: String) -> Item {
        let meta = &layer.metadata;
        let kind = if meta.text_details.is_some() {
            "Text"
        } else if meta.asset_data.is_some() {
            "Image"
        } else if fallback.is_empty() {
            "Item"
        } else {
            fallback
        };
        let mut item = Item::new(kind, id);
        let mut set = |name: &str, value: PropValue| {
            item.props.insert(name.into(), value);
        };
        set("x", PropValue::Number(layer.x));
        set("y", PropValue::Number(layer.y));
        set("width", PropValue::Number(layer.width));
        set("height", PropValue::Number(layer.height));
        if meta.qml_visible == Some(false) {
            set("visible", PropValue::Bool(false));
        }
        if let Some(opacity) = meta.opacity.filter(|o| *o < 1.) {
            // Some tools give percentages.
            let opacity = if opacity > 1. {
                opacity / 100.
            } else {
                opacity
            };
            set("opacity", PropValue::Number(opacity));
        }
        if let (Some(text), "Text") = (&meta.text_details, kind) {
            set(
                "text",
                PropValue::String(text.contents.clone().unwrap_or_else(|| layer.name.clone())),
            );
            if text.font_size > 0. {
                set(
                    "font.pixelSize",
                    PropValue::Int(text.font_size.round() as i64),
                );
            }
            if let Some(family) = text.font_family.as_ref().filter(|f| !f.is_empty()) {
                set("font.family", PropValue::String(family.clone()));
            }
            if let Some(color) = text.text_color.as_deref().and_then(Rgba::from_hex) {
                set("color", PropValue::Color(color));
            }
            if let Some(a) = text
                .horizontal_alignment
                .as_deref()
                .and_then(|a| alignment(a, false))
            {
                set("horizontalAlignment", PropValue::Enum(a.into()));
            }
            if let Some(a) = text
                .vertical_alignment
                .as_deref()
                .and_then(|a| alignment(a, true))
            {
                set("verticalAlignment", PropValue::Enum(a.into()));
            }
            if text.multiline == Some(true) {
                set("wrapMode", PropValue::Enum("WordWrap".into()));
            }
        } else if let Some(asset) = &meta.asset_data {
            let key = asset_key(&asset.asset_path);
            if let Some(source) = self.sources.get(&key) {
                set("source", PropValue::Url(source.clone()));
            }
        }
        item
    }

    /// `old` with `fresh`'s imported values: changed values updated, new layers added,
    /// layers no longer in the design removed. Items and values added in the editor stay.
    fn merge(
        &mut self,
        mut old: SceneDocument,
        fresh: &SceneDocument,
        file: &str,
    ) -> Result<SceneDocument, String> {
        let mut ops = Vec::new();
        let fresh_names: HashSet<&str> = fresh.items().map(|i| i.name.as_str()).collect();
        // Updates and additions, parents before children.
        let mut scratch = old.clone();
        for (id, _) in fresh.flatten() {
            let item = fresh.item(id).expect("flattened items exist");
            let target = if id == fresh.root() {
                Some(scratch.root())
            } else {
                scratch.find_by_name(&item.name).map(|i| i.id)
            };
            let step: Vec<Op> = match target {
                Some(target) => {
                    let existing = scratch.item(target).expect("found");
                    let info = scratch.types().get(&existing.type_name).cloned();
                    let changes: Vec<Op> = item
                        .props
                        .iter()
                        .filter(|(name, _)| info.as_ref().is_some_and(|i| i.prop(name).is_some()))
                        .filter(|(name, value)| existing.props.get(*name) != Some(*value))
                        .map(|(name, value)| Op::SetProp {
                            id: target,
                            state: None,
                            prop: name.clone(),
                            value: Some(value.clone()),
                        })
                        .collect();
                    if !changes.is_empty() {
                        self.report.updated += 1;
                    }
                    changes
                }
                None => {
                    let parent_name = item
                        .parent
                        .and_then(|p| fresh.item(p))
                        .map(|p| (p.id == fresh.root(), p.name.clone()));
                    let parent = match parent_name {
                        Some((false, name)) => scratch.find_by_name(&name).map(|p| p.id),
                        _ => None,
                    }
                    .unwrap_or(scratch.root());
                    let index = scratch.item(parent).map_or(0, |p| p.children.len());
                    let mut copy = item.clone();
                    copy.id = scene::ItemId::new();
                    self.report.added += 1;
                    vec![Op::InsertItem {
                        subtree: Subtree::single(copy),
                        parent,
                        index,
                    }]
                }
            };
            for op in step {
                scratch
                    .apply(op.clone())
                    .map_err(|e| format!("Could not merge {file}: {e}"))?;
                ops.push(op);
            }
        }
        // Removals: items an earlier import placed in this file whose layer is gone.
        let gone: Vec<String> = self
            .map
            .layers
            .values()
            .filter(|placed| placed.file == file && !placed.id.is_empty())
            .map(|placed| placed.id.clone())
            .filter(|id| !fresh_names.contains(id.as_str()))
            .collect();
        for name in gone {
            if let Some(item) = scratch.find_by_name(&name) {
                let op = Op::RemoveItem { id: item.id };
                if scratch.apply(op.clone()).is_ok() {
                    self.report.removed += 1;
                    ops.push(op);
                }
            }
        }
        old.apply_all(ops)
            .map_err(|e| format!("Could not merge {file}: {e}"))?;
        Ok(old)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("studio-bridge-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A login screen with a background image, a title, a button component holding a
    /// label, a skipped guide layer and, when `extra`, a subtitle.
    fn metadata(title_id: &str, title: &str, extra: bool, with_guide_note: bool) -> String {
        let subtitle = if extra {
            r#",{"name":"Subtitle","x":24,"y":90,"width":200,"height":20,"layerIndex":4,
                "metadata":{"qmlId":"subtitle","uuid":"u-sub","exportType":"child",
                "textDetails":{"fontSize":14,"contents":"Welcome back"}}}"#
        } else {
            ""
        };
        let note = if with_guide_note {
            r#",{"name":"Note","x":0,"y":0,"width":10,"height":10,"layerIndex":5,
                "metadata":{"qmlId":"note","uuid":"u-note","exportType":"child"}}"#
        } else {
            ""
        };
        format!(
            r##"{{
  "pluginInfo": {{"applicationId":"Generic","applicationName":"Figma","metadataVersion":"1.1"}},
  "documentInfo": {{"name":"Login"}},
  "artboards": [{{
    "name":"Login","x":100,"y":50,"width":360,"height":640,"layerIndex":0,
    "metadata":{{"qmlId":"login","uuid":"u-login","exportType":"component"}},
    "children":[
      {{"name":"Background","x":0,"y":0,"width":360,"height":640,"layerIndex":0,
        "metadata":{{"qmlId":"background","uuid":"u-bg","exportType":"child",
        "assetData":{{"assetPath":"/assets/bg.png"}}}}}},
      {{"name":"Title","x":24,"y":40,"width":300,"height":40,"layerIndex":1,
        "metadata":{{"qmlId":"{title_id}","uuid":"u-title","exportType":"child","opacity":0.8,
        "textDetails":{{"fontSize":28,"fontFamily":"Inter","textColor":"#ff2d9cdb",
        "horizontalAlignment":"center","contents":"{title}"}}}}}},
      {{"name":"Guide","x":0,"y":0,"width":360,"height":640,"layerIndex":2,
        "metadata":{{"qmlId":"guide","uuid":"u-guide","exportType":"skip"}}}},
      {{"name":"Sign in","x":24,"y":560,"width":312,"height":48,"layerIndex":3,
        "metadata":{{"qmlId":"signIn","uuid":"u-button","exportType":"component",
        "assetData":{{"assetPath":"/assets/button.png"}}}},
        "children":[
          {{"name":"Label","x":100,"y":12,"width":112,"height":24,"layerIndex":0,
            "metadata":{{"qmlId":"label","uuid":"u-label","exportType":"child",
            "textDetails":{{"fontSize":16,"contents":"Sign in"}}}}}}
        ]}}{subtitle}{note}
    ]
  }}]
}}"##
        )
    }

    fn package(json: &str) -> Package {
        Package {
            metadata: parse(json.as_bytes()).unwrap(),
            assets: HashMap::from([
                ("assets/bg.png".to_string(), b"bg".to_vec()),
                ("assets/button.png".to_string(), b"button".to_vec()),
            ]),
        }
    }

    fn load(dir: &Path, file: &str) -> SceneDocument {
        let name = file.trim_end_matches(".qml");
        let types = components::project_types(dir, &TypeRegistry::builtin(), Some(name));
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        let loaded = SceneDocument::from_qml_with_types(&text, Arc::new(types)).unwrap();
        assert!(loaded.warnings.is_empty(), "{:?}\n{text}", loaded.warnings);
        loaded.document
    }

    #[test]
    fn a_design_becomes_qml_files_and_assets() {
        let dir = TempDir::new("first");
        let report = import(
            &package(&metadata("title", "Sign in", false, false)),
            &dir.0,
        )
        .unwrap();
        assert_eq!(
            report.files,
            [dir.0.join("Login.qml"), dir.0.join("SignIn.qml")]
        );
        assert_eq!(report.assets, 2);
        assert!(report
            .summary()
            .starts_with("Imported Login (Figma) as 2 files"));
        assert_eq!(std::fs::read(dir.0.join("assets/bg.png")).unwrap(), b"bg");

        let button = load(&dir.0, "SignIn.qml");
        let root = button.item(button.root()).unwrap();
        assert_eq!(&*root.type_name, "Image");
        assert_eq!(
            root.props["source"],
            PropValue::Url("assets/button.png".into())
        );
        assert!(!root.props.contains_key("x"));
        let label = button.find_by_name("label").unwrap();
        assert_eq!(label.props["x"], PropValue::Number(100.));

        let login = load(&dir.0, "Login.qml");
        let root = login.item(login.root()).unwrap();
        assert_eq!(root.name, "login");
        assert_eq!(root.props["width"], PropValue::Number(360.));
        let names: Vec<&str> = root
            .children
            .iter()
            .map(|c| login.item(*c).unwrap().name.as_str())
            .collect();
        assert_eq!(
            names,
            ["background", "title", "signIn"],
            "the guide is skipped"
        );
        let title = login.find_by_name("title").unwrap();
        assert_eq!(&*title.type_name, "Text");
        assert_eq!(title.props["text"], PropValue::String("Sign in".into()));
        assert_eq!(title.props["font.pixelSize"], PropValue::Int(28));
        assert_eq!(
            title.props["font.family"],
            PropValue::String("Inter".into())
        );
        assert_eq!(title.props["opacity"], PropValue::Number(0.8));
        assert_eq!(
            title.props["horizontalAlignment"],
            PropValue::Enum("AlignHCenter".into())
        );
        let sign_in = login.find_by_name("signIn").unwrap();
        assert_eq!(&*sign_in.type_name, "SignIn");
        assert_eq!(sign_in.props["y"], PropValue::Number(560.));
        assert!(
            login.find_by_name("label").is_none(),
            "the label is in SignIn.qml"
        );

        let map: IdMap =
            serde_json::from_slice(&std::fs::read(dir.0.join(ID_MAP)).unwrap()).unwrap();
        assert_eq!(
            map.layers["u-title"],
            Placed {
                file: "Login.qml".into(),
                id: "title".into()
            }
        );
        assert_eq!(
            map.layers["u-button"],
            Placed {
                file: "SignIn.qml".into(),
                id: String::new()
            }
        );
        assert_eq!(
            map.layers["u-button@instance"],
            Placed {
                file: "Login.qml".into(),
                id: "signIn".into()
            }
        );
    }

    #[test]
    fn importing_again_merges_by_layer() {
        let dir = TempDir::new("merge");
        import(&package(&metadata("title", "Sign in", false, true)), &dir.0).unwrap();

        // In the editor: an item of our own, and a value the design does not set.
        let path = dir.0.join("Login.qml");
        let mut login = load(&dir.0, "Login.qml");
        let root = login.root();
        let title = login.find_by_name("title").unwrap().id;
        login
            .apply_all([
                Op::InsertItem {
                    subtree: Subtree::single(Item::new("Rectangle", "mine")),
                    parent: root,
                    index: 0,
                },
                Op::SetProp {
                    id: title,
                    state: None,
                    prop: "font.bold".into(),
                    value: Some(PropValue::Bool(true)),
                },
            ])
            .unwrap();
        std::fs::write(&path, login.to_qml()).unwrap();

        // The designer renames the title layer, changes its text, removes the note and adds
        // a subtitle.
        let report = import(
            &package(&metadata("heading", "Log in", true, false)),
            &dir.0,
        )
        .unwrap();
        assert_eq!(report.removed, 1, "{report:?}");
        assert_eq!(report.assets, 0, "unchanged assets are not copied again");
        let login = load(&dir.0, "Login.qml");
        let title = login.find_by_name("title").expect("the title keeps its id");
        assert!(login.find_by_name("heading").is_none());
        assert_eq!(title.props["text"], PropValue::String("Log in".into()));
        assert_eq!(title.props["font.bold"], PropValue::Bool(true));
        assert!(login.find_by_name("mine").is_some());
        assert!(login.find_by_name("note").is_none());
        let subtitle = login.find_by_name("subtitle").expect("added");
        assert_eq!(
            subtitle.props["text"],
            PropValue::String("Welcome back".into())
        );

        // Importing the same design again changes nothing.
        let before = std::fs::read_to_string(&path).unwrap();
        let report = import(
            &package(&metadata("heading", "Log in", true, false)),
            &dir.0,
        )
        .unwrap();
        assert_eq!(
            (report.added, report.updated, report.removed),
            (0, 0, 0),
            "{report:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn packages_and_global_coordinates_read() {
        let dir = TempDir::new("zip");
        let json = metadata("title", "Sign in", false, false)
            .replace(
                r#""metadataVersion":"1.1""#,
                r#""metadataVersion":"1.1","coordinateSystemScheme":"global""#,
            )
            .replace(r#""x":24,"y":40"#, r#""x":124,"y":90"#);
        let zip_path = dir.0.join("login.qtbridge");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("login/login.metadata", options).unwrap();
            std::io::Write::write_all(&mut zip, json.as_bytes()).unwrap();
            zip.start_file("login/assets/bg.png", options).unwrap();
            std::io::Write::write_all(&mut zip, b"bg").unwrap();
            zip.finish().unwrap();
        }
        let package = read_package(&zip_path).unwrap();
        assert_eq!(package.assets.len(), 1);
        let project = dir.0.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let report = import(&package, &project).unwrap();
        assert_eq!(report.missing_assets, ["assets/button.png"]);
        let login = load(&project, "Login.qml");
        let title = login.find_by_name("title").unwrap();
        assert_eq!(
            (title.props["x"].clone(), title.props["y"].clone()),
            (PropValue::Number(24.), PropValue::Number(40.))
        );

        assert!(read_package(&dir.0.join("nothing")).is_err());
        std::fs::write(dir.0.join("bad.metadata"), "{").unwrap();
        assert!(read_package(&dir.0.join("bad.metadata"))
            .unwrap_err()
            .contains("does not read"));
    }
}
