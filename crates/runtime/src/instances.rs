//! Parts of a design made while it runs: each row a view's delegate shows, what a Loader
//! loads, the page on top of a StackView, the inside of a project component's instance
//! and objects code makes with `createObject` or `Qt.createQmlObject`.
//!
//! Each is an *instance*: a document of its own whose items become objects in the same
//! engine as the file's, with fresh item ids, so handlers inside a delegate can set the
//! view's `currentIndex` or remove their row from a ListModel. Inside an instance, names
//! are looked up in the object itself, then the instance's ids and the delegate's roles
//! (`index`, `model`, `modelData`, each role by name), then the instance's root, then the
//! instance it is in, then the file's ids and root.
//!
//! The renderer asks for instances as it draws (see [`Runtime::ensure`]) and draws them
//! with what code changed in them (see [`Runtime::instances`]).

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use scene::{Evaluator, ItemId, PropValue, SceneDocument, Value};
use serde_json::{json, Value as Json};

use crate::{quote, setup, Host, Runtime};

/// What an instance is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceKind {
    /// A row of a view's delegate.
    Delegate { view: ItemId },
    /// What a Loader loads: it becomes the Loader's `item`.
    Loaded,
    /// The inside of a project component's instance: the signals its root emits reach
    /// the instance's own handlers.
    Component,
    /// A page on a StackView: it becomes the view's `currentItem`.
    Page,
    /// An object code made.
    Created,
}

/// An instance the renderer wants: made if it does not exist, else given new `roles` and
/// `base`.
#[derive(Clone)]
pub struct InstanceRequest {
    /// Names the instance, the same from frame to frame: the owner's id and the row.
    pub key: String,
    pub doc: SceneDocument,
    /// The delegate's roles, as the renderer sets them as the document's globals.
    pub roles: HashMap<String, PropValue>,
    /// Values the owner gives the instance's items, such as its root's size.
    pub base: Vec<(ItemId, String, PropValue)>,
    /// The item it is drawn in, which is its root's `parent`.
    pub owner: ItemId,
    pub kind: InstanceKind,
    /// Values to write on its root once it is made, as a JSON object: a page's
    /// properties from `push(page, { ... })`.
    pub props: Option<String>,
}

/// An instance as the renderer draws it.
#[derive(Clone)]
pub struct InstanceView {
    pub doc: Rc<SceneDocument>,
    /// The id each item of `doc` has in the running design.
    pub map: HashMap<ItemId, ItemId>,
    /// What code changed in it, by the ids of `doc`.
    pub overrides: Vec<(ItemId, String, PropValue)>,
    pub roles: HashMap<String, PropValue>,
    pub base: Vec<(ItemId, String, PropValue)>,
    pub owner: ItemId,
    pub kind: InstanceKind,
}

impl InstanceView {
    /// `doc`'s evaluator with the instance's base values and changes laid over it.
    pub fn apply<'a>(&self, mut eval: Evaluator<'a>) -> Evaluator<'a> {
        for (id, prop, value) in self.base.iter().chain(&self.overrides) {
            eval = eval.with_override(*id, prop, value.clone());
        }
        eval
    }
}

pub(crate) struct Instance {
    /// Dropped before `doc`, which it borrows.
    pub(crate) eval: Option<Evaluator<'static>>,
    doc: Rc<SceneDocument>,
    key: String,
    roles: HashMap<String, PropValue>,
    base: Vec<(ItemId, String, PropValue)>,
    map: HashMap<ItemId, ItemId>,
    owner: ItemId,
    kind: InstanceKind,
    root: usize,
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.eval = None;
    }
}

/// Where code's `createComponent(url)`, a `Component { id: name }` or
/// `createQmlObject(text)` comes from, as JSON: `{"url": ..}`, `{"name": ..}` or
/// `{"text": ..}`. The document it makes, beside `dir` and with `main`'s globals.
pub fn component_document(
    main: &SceneDocument,
    dir: Option<&Path>,
    desc: &Json,
) -> Option<SceneDocument> {
    let mut doc = if let Some(url) = desc.get("url").and_then(Json::as_str) {
        let file = url
            .trim_start_matches("qrc:/")
            .trim_start_matches("qrc:")
            .trim_start_matches("file://");
        let path = match dir {
            Some(dir) => dir.join(file.trim_start_matches("./")),
            None => file.into(),
        };
        let text = scene::files::read_to_string(&path).ok()?;
        let types = scene::components::file_types(&path, &scene::TypeRegistry::builtin());
        scene::SceneDocument::from_qml_with_types(&text, std::sync::Arc::new(types))
            .ok()?
            .document
    } else if let Some(name) = desc.get("name").and_then(Json::as_str) {
        main.component_document(name)?
    } else {
        let text = desc.get("text").and_then(Json::as_str)?;
        scene::SceneDocument::from_qml(&own_lines(text))
            .ok()?
            .document
    };
    doc.set_globals(main.globals().clone());
    Some(doc)
}

/// QML written on one line, as code passes it to `createQmlObject`, with each import on a
/// line of its own: `import QtQuick; Rectangle {}`.
fn own_lines(text: &str) -> String {
    let mut rest = text.trim_start();
    let mut out = String::new();
    while rest.starts_with("import ") {
        let end = rest.find([';', '\n']).unwrap_or(rest.len());
        out.push_str(rest[..end].trim());
        out.push('\n');
        rest = rest[(end + 1).min(rest.len())..].trim_start();
    }
    out.push_str(rest);
    out
}

fn role_json(value: &PropValue) -> Json {
    match value {
        PropValue::Number(n) => json!(n),
        PropValue::Int(n) => json!(n),
        PropValue::Bool(b) => json!(b),
        PropValue::Color(c) => json!(c.to_hex()),
        PropValue::String(s) | PropValue::Url(s) | PropValue::Enum(s) => json!(s),
        _ => Json::Null,
    }
}

fn roles_json(roles: &HashMap<String, PropValue>) -> String {
    let map: serde_json::Map<String, Json> = roles
        .iter()
        .map(|(k, v)| (k.clone(), role_json(v)))
        .collect();
    Json::Object(map).to_string()
}

impl Host {
    fn instance_doc(&self, n: u32) -> &'static SceneDocument {
        // SAFETY: the document lives as long as the instance, and callers do not keep the
        // reference past changes to the instances.
        unsafe { &*Rc::as_ptr(&self.instances[&n].doc) }
    }

    /// The document item `id` is in, and its id there.
    pub(crate) fn doc_of(&self, id: ItemId) -> (&'static SceneDocument, ItemId) {
        match self.inner.get(&id) {
            Some(&(n, inner)) => (self.instance_doc(n), inner),
            None => (self.doc(), id),
        }
    }

    fn instance_eval(&mut self, n: u32) -> &Evaluator<'static> {
        if self.instances[&n].eval.is_none() {
            let doc = self.instance_doc(n);
            let mut eval = Evaluator::new(doc, None);
            for (id, prop, value) in &self.instances[&n].base {
                eval = eval.with_override(*id, prop, value.clone());
            }
            for ((id, prop), value) in self.overrides.iter().chain(&self.animated) {
                if let Some(&(m, inner)) = self.inner.get(id) {
                    if m == n {
                        eval = eval.with_override(inner, prop, value.clone());
                    }
                }
            }
            self.instances.get_mut(&n).expect("listed").eval = Some(eval);
        }
        self.instances[&n].eval.as_ref().expect("just made")
    }

    /// `v` with an instance's ids as they are in the running design.
    fn globalize(&self, n: u32, v: Value) -> Value {
        let map = &self.instances[&n].map;
        match v {
            Value::Item(id) => Value::Item(map.get(&id).copied().unwrap_or(id)),
            Value::Group(id, name) => Value::Group(map.get(&id).copied().unwrap_or(id), name),
            Value::Array(values) => {
                Value::Array(values.into_iter().map(|v| self.globalize(n, v)).collect())
            }
            other => other,
        }
    }

    /// What `prop` of `id`, of the file or of an instance, is now.
    pub(crate) fn value_of(&mut self, id: ItemId, prop: &str) -> Value {
        match self.inner.get(&id).copied() {
            Some((n, inner)) => {
                let value = self.instance_eval(n).value(inner, prop);
                self.globalize(n, value)
            }
            None => self.eval().value(id, prop),
        }
    }

    pub(crate) fn declared_of(&mut self, id: ItemId, prop: &str) -> bool {
        match self.inner.get(&id).copied() {
            Some((n, inner)) => self.instance_eval(n).is_declared(inner, prop),
            None => self.eval().is_declared(id, prop),
        }
    }

    /// The item `id` is in: an instance's root is in its owner.
    pub(crate) fn parent_of(&self, id: ItemId) -> Option<ItemId> {
        match self.inner.get(&id) {
            Some(&(n, inner)) => {
                let instance = &self.instances[&n];
                match instance.doc.item(inner).and_then(|item| item.parent) {
                    Some(parent) => instance.map.get(&parent).copied(),
                    None => Some(instance.owner),
                }
            }
            None => self.doc().item(id).and_then(|item| item.parent),
        }
    }

    /// Makes `request`'s items objects: their number, the root's object index and the
    /// code that makes them in the engine.
    pub(crate) fn add_instance(&mut self, request: InstanceRequest) -> (u32, usize, String) {
        let n = self.next_instance;
        self.next_instance += 1;
        let doc = Rc::new(request.doc);
        let root = doc.root();
        let mut order = vec![root];
        order.extend(doc.items().map(|item| item.id).filter(|id| *id != root));
        // Indexes past the file's items that only the engine uses (timers) stay free.
        let spare = ItemId::from_qml_id("\u{0}engine only");
        while self.items.len() < self.next_index {
            self.items.push(spare);
        }
        let mut map = HashMap::new();
        let mut index = HashMap::new();
        for inner in &order {
            let global = ItemId::new();
            let i = self.items.len();
            self.items.push(global);
            self.index.insert(global, i);
            self.inner.insert(global, (n, *inner));
            map.insert(*inner, global);
            index.insert(*inner, i);
        }
        self.next_index = self.items.len();
        let root_index = index[&root];
        let owner = self.index.get(&request.owner).copied();
        let parent = self.inner.get(&request.owner).map(|(m, _)| *m);
        // Bindings that read the file's ids, or the ids of the instance this one is in,
        // run in the engine, which knows them.
        let mut words = self.engine_words.clone();
        words.extend(self.outer_names.iter().cloned());
        if let Some(m) = parent {
            words.extend(
                self.instances[&m]
                    .doc
                    .items()
                    .filter(|item| !item.name.is_empty())
                    .map(|item| item.name.clone()),
            );
        }
        let (objects, ready) = setup::objects_code(
            &doc,
            &order,
            &index,
            Some(n),
            &mut words,
            &mut self.warnings,
        );
        let js = |v: Option<usize>| v.map_or("null".to_string(), |v| v.to_string());
        let view = match request.kind {
            InstanceKind::Delegate { view } => self.index.get(&view).copied(),
            _ => None,
        };
        let mut code = format!(
            "__instance({n}, {}, {}, {root_index});\n{objects}__setRoles({n}, {}, {});\n__settle();\n{ready}",
            js(owner),
            parent.map_or("null".to_string(), |m| m.to_string()),
            quote(&roles_json(&request.roles)),
            js(view),
        );
        if let Some(o) = owner {
            code.push_str(&match request.kind {
                InstanceKind::Loaded => format!(
                    "__input({o}, 'item', __objects[{root_index}]); __input({o}, 'status', 'Ready'); __emitArgs({o}, 'loaded', []);\n"
                ),
                InstanceKind::Component => format!("__forward[{root_index}] = {o};\n"),
                InstanceKind::Page => {
                    format!("__input({o}, 'currentItem', __objects[{root_index}]);\n")
                }
                _ => String::new(),
            });
        }
        if let Some(props) = &request.props {
            code.push_str(&format!("__applyProps({root_index}, {});\n", quote(props)));
        }
        code.push_str("__settle();\n");
        self.by_key.insert(request.key.clone(), n);
        self.instances.insert(
            n,
            Instance {
                eval: None,
                doc,
                key: request.key,
                roles: request.roles,
                base: request.base,
                map,
                owner: request.owner,
                kind: request.kind,
                root: root_index,
            },
        );
        (n, root_index, code)
    }

    /// An object code makes from `desc` (see [`component_document`]) in the object at
    /// `parent`: its root's index and the code that makes it, or `None` if the
    /// component does not read.
    pub(crate) fn create(&mut self, desc: &str, parent: usize) -> Option<(usize, String)> {
        let desc: Json = serde_json::from_str(desc).ok()?;
        let main = self.doc();
        let doc = component_document(main, self.dir.as_deref(), &desc).or_else(|| {
            let name = desc.get("name")?.as_str()?;
            self.instances
                .values()
                .find_map(|instance| instance.doc.component_document(name))
        });
        let Some(doc) = doc else {
            self.warnings
                .push(format!("error: cannot make an object from {desc}"));
            return None;
        };
        let owner = self.items.get(parent).copied().unwrap_or(main.root());
        let key = format!("created:{}", self.next_instance);
        let (_, root, code) = self.add_instance(InstanceRequest {
            key,
            doc,
            roles: HashMap::new(),
            base: Vec::new(),
            owner,
            kind: InstanceKind::Created,
            props: None,
        });
        self.changed();
        Some((root, code))
    }

    /// Takes away the object code made whose root is at `root`: `obj.destroy()`.
    pub(crate) fn destroy(&mut self, root: usize) {
        let Some(n) = self
            .instances
            .iter()
            .find(|(_, instance)| instance.root == root && instance.kind == InstanceKind::Created)
            .map(|(n, _)| *n)
        else {
            return;
        };
        let instance = self.instances.remove(&n).expect("found");
        self.by_key.remove(&instance.key);
        for global in instance.map.values() {
            self.inner.remove(global);
        }
        self.overrides
            .retain(|(id, _), _| !instance.map.values().any(|g| g == id));
        self.changed();
    }
}

impl Runtime {
    /// The instances made so far, by key, as the renderer draws them.
    pub fn instances(&self) -> HashMap<String, InstanceView> {
        let host = self.host.borrow();
        let mut changes: HashMap<u32, Vec<(ItemId, String, PropValue)>> = HashMap::new();
        let mut overrides: Vec<_> = host.overrides.iter().collect();
        overrides.sort_by(|a, b| (a.0 .0, &a.0 .1).cmp(&(b.0 .0, &b.0 .1)));
        let mut animated: Vec<_> = host.animated.iter().collect();
        animated.sort_by(|a, b| (a.0 .0, &a.0 .1).cmp(&(b.0 .0, &b.0 .1)));
        for ((id, prop), value) in overrides.into_iter().chain(animated) {
            if let Some(&(n, inner)) = host.inner.get(id) {
                changes
                    .entry(n)
                    .or_default()
                    .push((inner, prop.clone(), value.clone()));
            }
        }
        host.instances
            .iter()
            .map(|(n, instance)| {
                (
                    instance.key.clone(),
                    InstanceView {
                        doc: instance.doc.clone(),
                        map: instance.map.clone(),
                        overrides: changes.remove(n).unwrap_or_default(),
                        roles: instance.roles.clone(),
                        base: instance.base.clone(),
                        owner: instance.owner,
                        kind: instance.kind,
                    },
                )
            })
            .collect()
    }

    /// Makes the instances `requests` name that do not exist yet, and gives those that do
    /// their new roles and base values. Whether anything changed, so the caller draws
    /// again.
    pub fn ensure(&mut self, requests: Vec<InstanceRequest>) -> bool {
        let mut changed = false;
        for request in requests {
            let existing = self.host.borrow().by_key.get(&request.key).copied();
            let code = match existing {
                Some(n) => {
                    let mut host = self.host.borrow_mut();
                    let view = match request.kind {
                        InstanceKind::Delegate { view } => host.index.get(&view).copied(),
                        _ => None,
                    };
                    let instance = host.instances.get_mut(&n).expect("listed");
                    if instance.roles == request.roles && instance.base == request.base {
                        continue;
                    }
                    let roles_changed = instance.roles != request.roles;
                    instance.roles = request.roles;
                    instance.base = request.base;
                    let roles = roles_json(&instance.roles);
                    host.changed();
                    if roles_changed {
                        format!(
                            "__setRoles({n}, {}, {}); __settle();",
                            quote(&roles),
                            view.map_or("null".to_string(), |v| v.to_string())
                        )
                    } else {
                        "__settle();".to_string()
                    }
                }
                None => self.host.borrow_mut().add_instance(request).2,
            };
            self.call(&code);
            changed = true;
        }
        if changed {
            self.after_change();
        }
        changed
    }

    /// The type of item `id`, of the file or of an instance.
    pub fn type_name(&self, id: ItemId) -> Option<String> {
        let host = self.host.borrow();
        let (doc, inner) = host.doc_of(id);
        doc.item(inner).map(|item| item.type_name.clone())
    }

    /// The item `id` is in, in the running design.
    pub fn parent(&self, id: ItemId) -> Option<ItemId> {
        self.host.borrow().parent_of(id)
    }
}
