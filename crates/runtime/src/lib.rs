//! Runs a scene document without Qt.
//!
//! A [`Runtime`] takes a [`SceneDocument`] and runs what makes it a working design rather
//! than a picture: the `function`s and `signal`s its items declare, their signal handlers
//! (`onClicked: ...`, `Component.onCompleted: ...`, `onWidthChanged: ...`), `Connections`
//! objects, `Timer`s, imported JavaScript files, `Qt.binding`, `Qt.callLater` and states'
//! `when` conditions, in an embedded JavaScript engine (Boa, which also runs in the
//! browser build).
//!
//! The work is split with [`scene::Evaluator`]. The evaluator keeps answering what each
//! property is, with anchors and layouts; the runtime only holds what code changed. A
//! value written by a handler breaks that property's binding, as in Qt, and is returned by
//! [`Runtime::overrides`] for the caller to lay over the document (with
//! [`Evaluator::with_override`]), so bindings that read it follow on their own. Bindings
//! the evaluator cannot work out, such as calls to the file's own functions, run in the
//! engine: each records the properties it reads and runs again when one of them changes.
//!
//! Nothing here changes the document.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use boa_engine::{Context, JsString, JsValue, NativeFunction, Source};
use scene::{
    ConnectionTarget, Evaluator, ItemId, PropKind, PropValue, SceneDocument, StateId, Value,
};
use serde_json::{json, Value as Json};

mod animate;
mod motion;

const PRELUDE: &str = include_str!("prelude.js");

/// Properties every item has, whether or not its type lists them.
const ITEM_PROPERTIES: &[&str] = &[
    "parent",
    "x",
    "y",
    "z",
    "width",
    "height",
    "implicitWidth",
    "implicitHeight",
    "visible",
    "opacity",
    "enabled",
    "rotation",
    "scale",
    "clip",
    "focus",
    "activeFocus",
    "state",
    "anchors",
];

/// Properties input sets on interactive items: a MouseArea's `pressed` while the pointer
/// is down on it, a control's `hovered`.
const INPUT_PROPERTIES: &[&str] = &[
    "pressed",
    "containsMouse",
    "containsPress",
    "hovered",
    "down",
    "checked",
    "mouseX",
    "mouseY",
    "pressedButtons",
    "opened",
    "position",
    "result",
];

/// What the engine asks the document through. The evaluator borrows the document, so the
/// document lives on the heap and the evaluator is dropped first.
struct Host {
    doc: *mut SceneDocument,
    eval: Option<Evaluator<'static>>,
    /// Object index to item. Indexes past the end are objects only the engine knows,
    /// such as timers.
    items: Vec<ItemId>,
    index: HashMap<ItemId, usize>,
    /// Values code wrote or the engine computed.
    overrides: HashMap<(ItemId, String), PropValue>,
    /// In-between values of transitions and Behaviors, shown over everything else until
    /// they end.
    animated: HashMap<(ItemId, String), PropValue>,
    /// The timeline that drives its properties, at the frame it is at.
    timeline: Option<(scene::TimelineId, f64)>,
    state: Option<StateId>,
    /// Properties with a `Behavior`, and the changes to them code made, with the value
    /// shown before each.
    behaviors: std::collections::HashSet<(ItemId, String)>,
    behavior_changes: Vec<((ItemId, String), Value)>,
    /// Whether changes start Behaviors: not while animations themselves write.
    capture: bool,
    /// ListModels' elements as code left them.
    lists: HashMap<ItemId, Vec<scene::list_model::ListElement>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.eval = None;
        // SAFETY: `doc` came from `Box::into_raw` in `Host::new`, and the only borrow of
        // it, the evaluator, is gone.
        drop(unsafe { Box::from_raw(self.doc) });
    }
}

impl Host {
    fn new(doc: &SceneDocument) -> Self {
        let doc = Box::into_raw(Box::new(doc.clone()));
        let mut host = Self {
            doc,
            eval: None,
            items: Vec::new(),
            index: HashMap::new(),
            overrides: HashMap::new(),
            animated: HashMap::new(),
            timeline: None,
            state: None,
            behaviors: Default::default(),
            behavior_changes: Vec::new(),
            capture: true,
            lists: HashMap::new(),
        };
        let root = host.doc().root();
        let mut items = vec![root];
        items.extend(
            host.doc()
                .items()
                .map(|item| item.id)
                .filter(|id| *id != root),
        );
        host.index = items.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        host.items = items;
        host.state = host.default_state();
        host
    }

    fn doc(&self) -> &'static SceneDocument {
        // SAFETY: the document lives until `self` is dropped, and nothing hands out a
        // reference that outlives the host: the evaluator is dropped first.
        unsafe { &*self.doc }
    }

    /// The root's `state` as the file sets it, if it names a state.
    fn default_state(&self) -> Option<StateId> {
        let doc = self.doc();
        let name = Evaluator::new(doc, None)
            .value(doc.root(), "state")
            .as_text()?;
        doc.states().iter().find(|s| s.name == name).map(|s| s.id)
    }

    fn eval(&mut self) -> &Evaluator<'static> {
        if self.eval.is_none() {
            let (timeline, frame) = match self.timeline {
                Some((t, f)) => (Some(t), f),
                None => (None, 0.),
            };
            let mut eval = Evaluator::new(self.doc(), self.state).with_timeline(timeline, frame);
            for ((id, prop), value) in self.overrides.iter().chain(&self.animated) {
                eval = eval.with_override(*id, prop, value.clone());
            }
            for (id, elements) in &self.lists {
                eval = eval.with_list(*id, elements.clone());
            }
            self.eval = Some(eval.with_default_root_size());
        }
        self.eval.as_ref().expect("just made")
    }

    fn changed(&mut self) {
        self.eval = None;
    }

    fn encode(&self, value: Value) -> Json {
        match value {
            Value::Undefined | Value::Anchor(..) | Value::Namespace(_) => json!({}),
            Value::Null => json!({"n": 1}),
            Value::Number(n) => json!({"v": n}),
            Value::Bool(b) => json!({"v": b}),
            Value::String(s) | Value::Enum(s) => json!({"v": s}),
            Value::Color(c) => json!({"v": c.to_hex()}),
            Value::Item(id) => match self.index.get(&id) {
                Some(i) => json!({"i": i}),
                None => json!({"n": 1}),
            },
            Value::Group(id, name) => match self.index.get(&id) {
                Some(i) => json!({"g": name, "o": i}),
                None => json!({}),
            },
            Value::Array(values) => {
                json!({"a": values.into_iter().map(|v| self.encode(v)).collect::<Vec<_>>()})
            }
        }
    }

    fn get(&mut self, i: usize, prop: &str) -> String {
        let Some(&id) = self.items.get(i) else {
            return String::new();
        };
        let doc = self.doc();
        let encoded = if prop == "state" && id == doc.root() {
            let name = self
                .state
                .and_then(|s| doc.state(s))
                .map_or(String::new(), |s| s.name.clone());
            json!({"v": name})
        } else if prop == "parent" {
            match doc.item(id).and_then(|item| item.parent) {
                Some(parent) => self.encode(Value::Item(parent)),
                None => json!({"n": 1}),
            }
        } else {
            let value = self.eval().value(id, prop);
            self.encode(value)
        };
        encoded.to_string()
    }

    fn has(&self, i: usize, prop: &str) -> bool {
        let Some(&id) = self.items.get(i) else {
            return false;
        };
        let doc = self.doc();
        if ITEM_PROPERTIES.contains(&prop) || INPUT_PROPERTIES.contains(&prop) {
            return true;
        }
        let Some(item) = doc.item(id) else {
            return false;
        };
        let group = format!("{prop}.");
        item.props.contains_key(prop)
            || doc.custom_property(id, prop).is_some()
            || doc.file_binding(id, prop).is_some()
            || doc.type_info(id).is_some_and(|info| {
                info.props
                    .iter()
                    .any(|spec| spec.name == prop || spec.name.starts_with(&group))
            })
    }

    fn kind(&self, id: ItemId, prop: &str) -> Option<PropKind> {
        let doc = self.doc();
        if let Some(custom) = doc.custom_property(id, prop) {
            return Some(match custom.type_name.as_str() {
                "real" | "double" | "number" => PropKind::Number,
                "int" => PropKind::Int,
                "bool" => PropKind::Bool,
                "string" => PropKind::String,
                "color" => PropKind::Color,
                "url" => PropKind::Url,
                _ => return None,
            });
        }
        doc.type_info(id)
            .and_then(|info| info.prop(prop))
            .map(|spec| spec.kind)
    }

    fn set(&mut self, i: usize, prop: &str, encoded: &str) {
        let Some(&id) = self.items.get(i) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Json>(encoded) else {
            return;
        };
        let doc = self.doc();
        if prop == "state" && id == doc.root() {
            let name = value.get("v").and_then(Json::as_str).unwrap_or("");
            let state = doc.states().iter().find(|s| s.name == name).map(|s| s.id);
            if name.is_empty() || state.is_some() {
                self.state = state;
                self.changed();
            }
            return;
        }
        let key = (id, prop.to_string());
        let kind = self.kind(id, prop);
        let prop_value = if value.get("n").is_some() {
            None
        } else if let Some(i) = value.get("i").and_then(Json::as_u64) {
            self.items.get(i as usize).map(|id| PropValue::ItemRef(*id))
        } else {
            match value.get("v") {
                Some(Json::Number(n)) => {
                    let n = n.as_f64().unwrap_or(0.);
                    Some(match kind {
                        Some(PropKind::Int) => PropValue::Int(n.round() as i64),
                        Some(PropKind::String) => PropValue::String(Value::Number(n).to_text()),
                        _ => PropValue::Number(n),
                    })
                }
                Some(Json::Bool(b)) => Some(PropValue::Bool(*b)),
                Some(Json::String(s)) => Some(match kind {
                    Some(PropKind::Color) => scene::eval::parse_color(s)
                        .map_or_else(|| PropValue::String(s.clone()), PropValue::Color),
                    Some(PropKind::Enum(_)) => PropValue::Enum(s.clone()),
                    Some(PropKind::Url) => PropValue::Url(s.clone()),
                    Some(PropKind::Number) => PropValue::Number(s.trim().parse().unwrap_or(0.)),
                    Some(PropKind::Int) => PropValue::Int(s.trim().parse().unwrap_or(0)),
                    Some(PropKind::Bool) => PropValue::Bool(!s.is_empty()),
                    _ => PropValue::String(s.clone()),
                }),
                _ => None,
            }
        };
        let old = self.overrides.get(&key).cloned();
        if old == prop_value {
            return;
        }
        if self.capture && self.behaviors.contains(&key) {
            let shown = self.eval().value(id, prop);
            self.behavior_changes.push((key.clone(), shown));
        }
        match prop_value {
            Some(v) => {
                if old.as_ref() == Some(&v) {
                    return;
                }
                self.overrides.insert(key, v);
            }
            None => {
                if self.overrides.remove(&key).is_none() {
                    return;
                }
            }
        }
        self.changed();
    }

    /// A ListModel's elements as JSON rows, each role's value worked out.
    fn rows(&mut self, i: usize) -> String {
        let Some(&id) = self.items.get(i) else {
            return String::new();
        };
        let Some(elements) = self.doc().list_elements(id) else {
            return "[]".into();
        };
        let eval = self.eval();
        let rows: Vec<Json> = elements
            .iter()
            .map(|element| {
                let row: serde_json::Map<String, Json> = element
                    .iter()
                    .map(|(role, source)| {
                        let value = match eval.eval(id, source) {
                            Value::Number(n) => json!(n),
                            Value::Bool(b) => json!(b),
                            Value::Color(c) => json!(c.to_hex()),
                            Value::Undefined | Value::Null => Json::Null,
                            other => json!(other.to_text()),
                        };
                        (role.clone(), value)
                    })
                    .collect();
                Json::Object(row)
            })
            .collect();
        Json::Array(rows).to_string()
    }

    /// Shows a ListModel's rows as code left them.
    fn set_rows(&mut self, i: usize, rows: &str) {
        let Some(&id) = self.items.get(i) else { return };
        let Ok(Json::Array(rows)) = serde_json::from_str::<Json>(rows) else {
            return;
        };
        let elements = rows
            .iter()
            .filter_map(Json::as_object)
            .map(|row| {
                row.iter()
                    .map(|(role, value)| (role.clone(), value.to_string()))
                    .collect()
            })
            .collect();
        self.lists.insert(id, elements);
        self.changed();
    }

    fn global(&self, name: &str) -> String {
        let Some(value) = self.doc().global(name) else {
            return String::new();
        };
        let value = match value {
            PropValue::Number(n) => Value::Number(*n),
            PropValue::Int(n) => Value::Number(*n as f64),
            PropValue::Bool(b) => Value::Bool(*b),
            PropValue::String(s) | PropValue::Url(s) | PropValue::Enum(s) => {
                Value::String(s.clone())
            }
            PropValue::Color(c) => Value::Color(*c),
            _ => return String::new(),
        };
        self.encode(value).to_string()
    }
}

/// A document running. See the module docs.
pub struct Runtime {
    context: Context,
    host: Rc<RefCell<Host>>,
    /// Whether the document has timers, so the caller knows to call [`Runtime::advance`].
    timers: bool,
    /// Errors from setting up, before any code ran.
    setup: Vec<String>,
    /// Animations, transitions and Behaviors running, and what drives them.
    motion: motion::Motion,
}

fn text_arg(args: &[JsValue], n: usize, context: &mut Context) -> String {
    args.get(n)
        .and_then(|v| v.to_string(context).ok())
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default()
}

fn index_arg(args: &[JsValue], n: usize) -> usize {
    args.get(n).and_then(JsValue::as_number).unwrap_or(-1.) as usize
}

/// A JavaScript string literal.
pub(crate) fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("strings serialize")
}

/// `source` as the body of a function returning its value: a binding is an expression
/// or a block with `return`.
fn returning(source: &str) -> String {
    let source = source.trim();
    if source.starts_with('{') && !looks_like_object_literal(source) {
        source.to_string()
    } else {
        format!("{{ return ({source}\n); }}")
    }
}

fn looks_like_object_literal(source: &str) -> bool {
    let inner = source[1..].trim_start();
    inner.starts_with('}')
        || inner.split_once(':').is_some_and(|(key, _)| {
            let key = key.trim().trim_matches(|c| c == '"' || c == '\'');
            !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
}

/// A handler's body: an expression or a block, run as statements. A handler written as
/// a function (`onPressed: (event) => { ... }` or `function (event) { ... }`) is called
/// with the signal's arguments.
pub(crate) fn handler_body(source: &str) -> String {
    let source = source.trim();
    if is_function_expression(source) {
        return format!("return ({source}\n).apply(this, arguments);");
    }
    match source.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        Some(inner) => inner.to_string(),
        None => source.to_string(),
    }
}

/// Whether `source` is a function expression: `function (a) { ... }`, `(a) => ...` or
/// `a => ...`.
fn is_function_expression(source: &str) -> bool {
    let source = source.trim();
    if let Some(rest) = source.strip_prefix("function") {
        return rest
            .trim_start()
            .starts_with(|c: char| c == '(' || c.is_alphabetic());
    }
    let head = if source.starts_with('(') {
        match source.find(')') {
            Some(close) => {
                let params = &source[1..close];
                if !params.chars().all(|c| {
                    c.is_alphanumeric() || c == '_' || c == '$' || c == ',' || c.is_whitespace()
                }) {
                    return false;
                }
                &source[close + 1..]
            }
            None => return false,
        }
    } else {
        source.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
    };
    head.trim_start().starts_with("=>")
}

/// `function f(a: int, b): string { ... }` without QML's type annotations, as plain
/// JavaScript, with its name. `None` if it does not look like a function.
fn plain_function(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix("function")?.trim_start();
    let open = rest.find('(')?;
    let name = rest[..open].trim().to_string();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    {
        return None;
    }
    let close = open + rest[open..].find(')')?;
    let params: Vec<String> = rest[open + 1..close]
        .split(',')
        .map(|p| p.split(':').next().unwrap_or("").trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let after = &rest[close + 1..];
    let body = &after[after.find('{')?..];
    Some((
        name.clone(),
        format!("function {name}({}) {body}", params.join(", ")),
    ))
}

/// The name and parameter names of `signal name(type a, b: type)`.
fn signal_declaration(text: &str) -> Option<(String, Vec<String>)> {
    let rest = text.trim().strip_prefix("signal")?.trim_start();
    let (name, params) = match rest.find('(') {
        Some(open) => {
            let close = rest.rfind(')')?;
            (&rest[..open], &rest[open + 1..close])
        }
        None => (rest.trim_end_matches(';'), ""),
    };
    let params = params
        .split(',')
        .filter_map(|p| {
            let p = p.trim();
            if p.is_empty() {
                return None;
            }
            match p.split_once(':') {
                Some((name, _)) => Some(name.trim().to_string()),
                None => p.split_whitespace().last().map(str::to_string),
            }
        })
        .collect();
    Some((name.trim().to_string(), params))
}

/// The parameters Qt passes to a built-in signal's handler.
fn builtin_params(type_name: &str, signal: &str) -> &'static str {
    let short = type_name.rsplit('.').next().unwrap_or(type_name);
    match (short, signal) {
        (
            "MouseArea",
            "clicked" | "pressed" | "released" | "doubleClicked" | "pressAndHold"
            | "positionChanged",
        ) => "mouse",
        (_, "wheel") => "wheel",
        ("TapHandler", "tapped" | "singleTapped" | "doubleTapped") => "eventPoint, button",
        (_, "linkActivated" | "linkHovered") => "link",
        ("ComboBox", "activated" | "highlighted") => "index",
        ("ComboBox", "accepted") => "",
        _ if signal.starts_with("keys.") => "event",
        _ => "",
    }
}

/// Top-level names a JavaScript file defines: its functions and variables.
fn script_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0i32;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if depth == 0 {
            let word = |prefix: &str| {
                trimmed.strip_prefix(prefix).and_then(|rest| {
                    let name: String = rest
                        .trim_start()
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                        .collect();
                    (!name.is_empty()).then_some(name)
                })
            };
            if let Some(name) = word("function ")
                .or_else(|| word("var "))
                .or_else(|| word("let "))
                .or_else(|| word("const "))
            {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
    }
    names
}

impl Runtime {
    /// Starts `doc`: sets up its objects, computes its bindings and runs every
    /// `Component.onCompleted`. `dir` is the file's folder, where imported scripts are.
    pub fn new(doc: &SceneDocument, dir: Option<&Path>) -> Self {
        let host = Rc::new(RefCell::new(Host::new(doc)));
        let mut context = Context::default();
        Self::register(&mut context, &host);
        let mut runtime = Self {
            context,
            host,
            timers: false,
            setup: Vec::new(),
            motion: motion::Motion::default(),
        };
        if let Err(err) = runtime.context.eval(Source::from_bytes(PRELUDE)) {
            runtime.setup.push(format!("error: runtime: {err}"));
            return runtime;
        }
        let code = runtime.setup_code(doc, dir);
        if let Err(err) = runtime.context.eval(Source::from_bytes(code.as_str())) {
            runtime.setup.push(format!("error: {err}"));
        }
        runtime.start_motion(doc);
        runtime
    }

    fn register(context: &mut Context, host: &Rc<RefCell<Host>>) {
        let h = host.clone();
        // SAFETY (all of them): the closures capture only an `Rc` to the host, which holds no
        // garbage-collected values, so there is nothing for the collector to trace.
        let get = unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let i = index_arg(args, 0);
                let prop = text_arg(args, 1, context);
                let out = h.borrow_mut().get(i, &prop);
                Ok(JsValue::from(JsString::from(out.as_str())))
            })
        };
        let h = host.clone();
        let set = unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let i = index_arg(args, 0);
                let prop = text_arg(args, 1, context);
                let value = text_arg(args, 2, context);
                h.borrow_mut().set(i, &prop, &value);
                Ok(JsValue::undefined())
            })
        };
        let h = host.clone();
        let has = unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let i = index_arg(args, 0);
                let prop = text_arg(args, 1, context);
                Ok(JsValue::from(h.borrow().has(i, &prop)))
            })
        };
        let h = host.clone();
        let global = unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let name = text_arg(args, 0, context);
                let out = h.borrow().global(&name);
                Ok(JsValue::from(JsString::from(out.as_str())))
            })
        };
        let h = host.clone();
        let rows = unsafe {
            NativeFunction::from_closure(move |_, args, _| {
                let out = h.borrow_mut().rows(index_arg(args, 0));
                Ok(JsValue::from(JsString::from(out.as_str())))
            })
        };
        let h = host.clone();
        let set_rows = unsafe {
            NativeFunction::from_closure(move |_, args, context| {
                let i = index_arg(args, 0);
                let rows = text_arg(args, 1, context);
                h.borrow_mut().set_rows(i, &rows);
                Ok(JsValue::undefined())
            })
        };
        for (name, length, function) in [
            ("__host_get", 2, get),
            ("__host_set", 3, set),
            ("__host_has", 2, has),
            ("__host_global", 1, global),
            ("__host_rows", 1, rows),
            ("__host_set_rows", 2, set_rows),
        ] {
            context
                .register_global_callable(JsString::from(name), length, function)
                .expect("a fresh context takes globals");
        }
    }

    /// The code that builds the document's objects.
    fn setup_code(&mut self, doc: &SceneDocument, dir: Option<&Path>) -> String {
        let host = self.host.borrow();
        let items = host.items.clone();
        let index = host.index.clone();
        drop(host);
        let mut code = String::new();
        let mut next = items.len();
        let scripts: Vec<_> = items.iter().map(|id| doc.item_script(*id)).collect();

        // Imported scripts, as objects of their top-level names.
        let mut namespaces: Vec<String> = Vec::new();
        for (file, name) in doc.script_imports() {
            let path: PathBuf = match dir {
                Some(dir) => dir.join(&file),
                None => PathBuf::from(&file),
            };
            let Ok(text) = scene::files::read_to_string(&path) else {
                self.setup.push(format!(
                    "warning: {file} could not be read, so {name} is empty"
                ));
                code.push_str(&format!("var {name} = {{}};\n"));
                continue;
            };
            let body: String = text
                .lines()
                .filter(|line| {
                    let line = line.trim_start();
                    !line.starts_with(".pragma") && !line.starts_with(".import")
                })
                .collect::<Vec<_>>()
                .join("\n");
            let exports: Vec<String> = script_names(&body)
                .iter()
                .map(|n| format!("{}: typeof {n} === 'undefined' ? undefined : {n}", quote(n)))
                .collect();
            code.push_str(&format!(
                "var {name} = (function () {{\n{body}\n;return {{ {} }};\n}})();\n",
                exports.join(", ")
            ));
            namespaces.push(name);
        }

        // Objects, then their members, so code can name any of them.
        for (i, id) in items.iter().enumerate() {
            let item = doc.item(*id).expect("listed");
            code.push_str(&format!(
                "__object({i}, {}, {});\n",
                quote(&item.type_name),
                quote(&item.name)
            ));
        }
        for (i, id) in items.iter().enumerate() {
            let item = doc.item(*id).expect("listed");
            if scene::animation::is_animation(item.type_name.rsplit('.').next().unwrap_or("")) {
                code.push_str(&format!("__animation({i});\n"));
            }
        }
        let mut params: HashMap<(usize, String), String> = HashMap::new();
        let mut functions: Vec<String> = Vec::new();
        for (i, script) in scripts.iter().enumerate() {
            for text in &script.signals {
                if let Some((name, names)) = signal_declaration(text) {
                    code.push_str(&format!("__signal({i}, {});\n", quote(&name)));
                    params.insert((i, name), names.join(", "));
                }
            }
            for text in &script.functions {
                match plain_function(text) {
                    Some((name, source)) => {
                        code.push_str(&format!(
                            "__function({i}, {}, {});\n",
                            quote(&name),
                            quote(&source)
                        ));
                        functions.push(name);
                    }
                    None => self.setup.push(format!("warning: cannot read {text}")),
                }
            }
        }
        // Timers become objects of their own.
        let mut timer_code = String::new();
        for (owner, script) in scripts.iter().enumerate() {
            for timer in &script.timers {
                let t = next;
                next += 1;
                timer_code.push_str(&format!(
                    "__object({t}, \"Timer\", {}, {{interval: 1, running: 1, repeat: 1, triggeredOnStart: 1}});\n",
                    quote(timer.id.as_deref().unwrap_or(""))
                ));
                for (prop, default) in [
                    ("interval", "1000"),
                    ("running", "false"),
                    ("repeat", "false"),
                    ("triggeredOnStart", "false"),
                ] {
                    if timer.property(prop).is_none() {
                        timer_code.push_str(&format!("__assigned[{t}].{prop} = {default};\n"));
                    }
                }
                for (prop, _, source) in &timer.properties {
                    timer_code.push_str(&format!(
                        "__binding({t}, {}, {}, {});\n",
                        quote(prop),
                        quote(&returning(source)),
                        quote(&format!("Timer.{prop}"))
                    ));
                }
                for (name, source) in &timer.handlers {
                    if let Some(signal) = scene::signal_of(name) {
                        timer_code.push_str(&format!(
                            "__handler({t}, {}, \"\", {}, {});\n",
                            quote(&signal),
                            quote(&handler_body(source)),
                            quote(&format!("Timer.{name}"))
                        ));
                    }
                }
                timer_code.push_str(&format!("__timer({t});\n"));
                let _ = owner;
                if let Some(id) = &timer.id {
                    functions.push(id.clone());
                }
                self.timers = true;
            }
        }
        // Timers' code runs in its own scope; ids of timers are known before handlers.
        code.push_str(&timer_code);

        let mut completed = String::new();
        for (i, id) in items.iter().enumerate() {
            let item = doc.item(*id).expect("listed");
            let label = if item.name.is_empty() {
                item.type_name.clone()
            } else {
                item.name.clone()
            };
            for (name, source) in &scripts[i].handlers {
                let where_ = format!("{label}.{name}");
                let body = handler_body(source);
                if name == "Component.onCompleted" {
                    completed.push_str(&format!(
                        "(function () {{ var f = __compile({i}, {}, {}); if (f) try {{ f.call(__objects[{i}]); }} catch (e) {{ __error({}, e); }} }})();\n",
                        quote(&format!("function () {{{body}\n}}")),
                        quote(&where_),
                        quote(&where_)
                    ));
                    continue;
                }
                let signal = match name.split_once('.') {
                    Some(("Keys", handler)) => match scene::signal_of(handler) {
                        Some(s) => format!("keys.{s}"),
                        None => continue,
                    },
                    // A group's own signals and changes: `first.onMoved`,
                    // `drag.onActiveChanged`.
                    Some((group, handler))
                        if group.starts_with(|c: char| c.is_ascii_lowercase()) =>
                    {
                        match scene::signal_of(handler) {
                            Some(s) => format!("{group}.{s}"),
                            None => continue,
                        }
                    }
                    Some(_) => continue,
                    None => match scene::signal_of(name) {
                        Some(s) => s,
                        None => continue,
                    },
                };
                let given = params
                    .get(&(i, signal.clone()))
                    .cloned()
                    .unwrap_or_else(|| builtin_params(&item.type_name, &signal).to_string());
                code.push_str(&format!(
                    "__handler({i}, {}, {}, {}, {});\n",
                    quote(&signal),
                    quote(&given),
                    quote(&body),
                    quote(&where_)
                ));
            }
            for connection in &item.connections {
                let target = match &connection.target {
                    ConnectionTarget::Item(target) => match index.get(target) {
                        Some(t) => format!("__objects[{t}]"),
                        None => continue,
                    },
                    ConnectionTarget::Expr(source) if source.trim().is_empty() => {
                        "parent".to_string()
                    }
                    ConnectionTarget::Expr(source) => source.clone(),
                };
                let target_type = match &connection.target {
                    ConnectionTarget::Item(t) => doc
                        .item(*t)
                        .map(|t| t.type_name.clone())
                        .unwrap_or_default(),
                    ConnectionTarget::Expr(_) => String::new(),
                };
                for handler in &connection.handlers {
                    let given = if handler.params.is_empty() {
                        builtin_params(&target_type, &handler.signal).to_string()
                    } else {
                        handler.params.clone()
                    };
                    code.push_str(&format!(
                        "__connection({i}, {}, {}, {}, {}, {});\n",
                        quote(&target),
                        quote(&handler.signal),
                        quote(&given),
                        quote(&handler_body(&handler.body)),
                        quote(&format!(
                            "{label}.Connections.on{}",
                            capitalized(&handler.signal)
                        ))
                    ));
                }
            }
        }

        // Bindings the evaluator cannot work out run here.
        let eval = Evaluator::new(doc, None);
        // ListModels change from code (`fruits.get(0).name`), which only the engine sees.
        let lists: Vec<&str> = doc
            .items()
            .filter(|item| item.type_name == scene::list_model::LIST_MODEL && !item.name.is_empty())
            .map(|item| item.name.as_str())
            .collect();
        let needs_engine = |source: &str| {
            let words: Vec<&str> = source
                .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .filter(|w| !w.is_empty())
                .collect();
            words.iter().any(|w| {
                functions.iter().any(|f| f == w)
                    || namespaces.iter().any(|n| n == w)
                    || lists.contains(w)
            })
        };
        for (i, id) in items.iter().enumerate() {
            let item = doc.item(*id).expect("listed");
            let mut bindings: Vec<(String, String)> = Vec::new();
            // A ScriptAction's `script` is code to run, not a value.
            let script_action = item.type_name.rsplit('.').next() == Some("ScriptAction");
            for (prop, value) in &item.props {
                if script_action && prop == "script" {
                    continue;
                }
                if let PropValue::Binding(expr) = value {
                    bindings.push((prop.clone(), expr.source.clone()));
                }
            }
            for custom in &item.custom {
                if let Some(expr) = &custom.value {
                    bindings.push((custom.name.clone(), expr.source.clone()));
                }
            }
            for (prop, source) in doc.file_bindings(*id) {
                let last = prop.rsplit('.').next().unwrap_or(&prop);
                if scene::signal_of(last).is_none()
                    && doc.custom_property(*id, &prop).is_none()
                    && !(script_action && prop == "script")
                {
                    bindings.push((prop, source));
                }
            }
            for (prop, source) in bindings {
                if !eval.eval(*id, &source).is_undefined() && !needs_engine(&source) {
                    continue;
                }
                code.push_str(&format!(
                    "__binding({i}, {}, {}, {});\n",
                    quote(&prop),
                    quote(&returning(&source)),
                    quote(&format!(
                        "{}.{prop}",
                        if item.name.is_empty() {
                            &item.type_name
                        } else {
                            &item.name
                        }
                    ))
                ));
            }
        }
        for state in doc.states() {
            if let Some(when) = &state.when {
                code.push_str(&format!(
                    "__stateWhen({}, {});\n",
                    quote(&state.name),
                    quote(&when.source)
                ));
            }
        }
        code.push_str("__settle();\n");
        code.push_str(&completed);
        code.push_str("__settle();\n");
        code
    }

    fn call(&mut self, code: &str) -> Option<JsValue> {
        match self.context.eval(Source::from_bytes(code)) {
            Ok(value) => Some(value),
            Err(err) => {
                self.setup.push(format!("error: {err}"));
                None
            }
        }
    }

    fn index(&self, id: ItemId) -> Option<usize> {
        self.host.borrow().index.get(&id).copied()
    }

    /// Emits `signal` on `id` with `args`, running its handlers and then everything that
    /// follows from what they changed.
    pub fn emit(&mut self, id: ItemId, signal: &str, args: &[Json]) {
        let Some(i) = self.index(id) else { return };
        let args = Json::Array(args.to_vec()).to_string();
        self.call(&format!(
            "__emit({i}, {}, {});",
            quote(signal),
            quote(&args)
        ));
        self.after_change();
    }

    /// Whether `id` has a handler for `signal`.
    pub fn handles(&mut self, id: ItemId, signal: &str) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        self.call(&format!("__handles({i}, {})", quote(signal)))
            .is_some_and(|v| v.to_boolean())
    }

    /// Sets a property from outside, as input does (`pressed`, `containsMouse`), without
    /// counting it as written by code, then lets bindings and change handlers follow.
    pub fn input(&mut self, id: ItemId, prop: &str, value: Json) {
        self.input_quietly(id, prop, value);
        self.after_change();
    }

    /// [`Runtime::input`] without starting transitions or Behaviors.
    fn input_quietly(&mut self, id: ItemId, prop: &str, value: Json) {
        let Some(i) = self.index(id) else { return };
        self.call(&format!(
            "__input({i}, {}, JSON.parse({})); __settle();",
            quote(prop),
            quote(&value.to_string())
        ));
    }

    /// Whether `prop` of `id` has a value of its own, from the file or from code, rather
    /// than its type's default.
    pub fn declared(&self, id: ItemId, prop: &str) -> bool {
        let mut host = self.host.borrow_mut();
        host.overrides.contains_key(&(id, prop.to_string())) || host.eval().is_declared(id, prop)
    }

    /// The item keyboard input goes to: the one `forceActiveFocus()` was last called on,
    /// else the first whose `focus` is true, else the root.
    pub fn focused(&mut self) -> ItemId {
        let items = self.host.borrow().items.clone();
        let called = self
            .call("__focus")
            .and_then(|v| v.as_number())
            .filter(|n| *n >= 0.)
            .and_then(|n| items.get(n as usize).copied());
        called
            .or_else(|| {
                items
                    .iter()
                    .copied()
                    .find(|id| self.value(*id, "focus") == Value::Bool(true))
            })
            .unwrap_or(items[0])
    }

    /// Delivers a key to the focused item and on up its parents until a handler accepts
    /// it. `key` is Qt's name for it (`Key_Return`, `Key_A`), `text` what it types, and
    /// `pressed` whether it went down (else up). Whether a handler accepted it.
    pub fn key(&mut self, key: &str, text: &str, modifiers: i64, pressed: bool) -> bool {
        let id = self.focused();
        let Some(i) = self.index(id) else {
            return false;
        };
        let specific = if pressed { specific_key(key) } else { None };
        let event = json!({
            "key": key,
            "text": text,
            "modifiers": modifiers,
            "isAutoRepeat": false,
            "count": 1,
        });
        let accepted = self
            .call(&format!(
                "__key({i}, {}, {}, {});",
                quote(if pressed { "pressed" } else { "released" }),
                specific.map_or("null".to_string(), quote),
                quote(&event.to_string())
            ))
            .is_some_and(|v| v.to_boolean());
        self.after_change();
        accepted
    }

    /// Calls `method` of `id` with no arguments, as code would: `dialog.open()`.
    pub fn invoke(&mut self, id: ItemId, method: &str) {
        let Some(i) = self.index(id) else { return };
        self.call(&format!(
            "(function () {{ var o = __objects[{i}]; var f = o && o[{m}]; if (typeof f === 'function') f.call(o); }})(); __settle();",
            m = quote(method)
        ));
        self.after_change();
    }

    /// Records where the pointer went down, in the root's coordinates, for `Menu.popup()`.
    pub fn set_pointer(&mut self, point: (f64, f64)) {
        self.call(&format!("__pointer = [{}, {}];", point.0, point.1));
    }

    /// Gives `id` the keyboard focus, as `forceActiveFocus()` does.
    pub fn focus(&mut self, id: ItemId) {
        let Some(i) = self.index(id) else { return };
        self.call(&format!("__setFocus({i});"));
        self.after_change();
    }

    /// Moves the clock on by `ms` milliseconds: timers that come due fire, and
    /// animations, transitions and timelines move on.
    pub fn advance(&mut self, ms: f64) {
        if self.timers {
            self.call(&format!("__advance({ms});"));
        }
        self.step_motion(ms);
        self.after_change();
    }

    /// Whether the design has anything that moves with the clock: timers, animations,
    /// transitions, Behaviors or timelines. The caller calls [`Runtime::advance`] while
    /// it does.
    pub fn needs_clock(&self) -> bool {
        self.timers || self.motion.needs_clock()
    }

    /// ListModels whose elements code changed, as it left them.
    pub fn lists(&self) -> Vec<(ItemId, Vec<scene::list_model::ListElement>)> {
        self.host
            .borrow()
            .lists
            .iter()
            .map(|(id, elements)| (*id, elements.clone()))
            .collect()
    }

    /// The timeline that drives its properties and the frame it is at.
    pub fn timeline(&self) -> Option<(scene::TimelineId, f64)> {
        self.host.borrow().timeline
    }

    /// Whether the document has timers, which need [`Runtime::advance`].
    pub fn has_timers(&self) -> bool {
        self.timers
    }

    /// Whether any timer is running now.
    pub fn timers_running(&mut self) -> bool {
        self.timers
            && self
                .call("__runningTimers()")
                .is_some_and(|v| v.to_boolean())
    }

    /// The values code changed or computed, to lay over the document.
    pub fn overrides(&self) -> Vec<(ItemId, String, PropValue)> {
        let host = self.host.borrow();
        let mut out: Vec<_> = host
            .overrides
            .iter()
            .map(|((id, prop), value)| (*id, prop.clone(), value.clone()))
            .collect();
        out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        // In-between values come last, so they win.
        let mut animated: Vec<_> = host
            .animated
            .iter()
            .map(|((id, prop), value)| (*id, prop.clone(), value.clone()))
            .collect();
        animated.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        out.extend(animated);
        out
    }

    /// The state the root is in now.
    pub fn state(&self) -> Option<StateId> {
        self.host.borrow().state
    }

    /// What `prop` of `id` is now, as the canvas shows it.
    pub fn value(&self, id: ItemId, prop: &str) -> Value {
        let mut host = self.host.borrow_mut();
        if prop == "state" && id == host.doc().root() {
            let name = host
                .state
                .and_then(|s| host.doc().state(s))
                .map_or(String::new(), |s| s.name.clone());
            return Value::String(name);
        }
        host.eval().value(id, prop)
    }

    /// What `console.log` and errors printed since the last call.
    pub fn take_messages(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.setup);
        if let Some(value) = self.call("JSON.stringify(__log.splice(0, __log.length))") {
            if let Some(text) = value.as_string() {
                if let Ok(list) = serde_json::from_str::<Vec<String>>(&text.to_std_string_escaped())
                {
                    out.extend(list);
                }
            }
        }
        out
    }
}

/// The `Keys` signal Qt has for one key, such as `returnPressed` for `Key_Return`.
fn specific_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "Key_Return" => "returnPressed",
        "Key_Enter" => "enterPressed",
        "Key_Escape" => "escapePressed",
        "Key_Space" => "spacePressed",
        "Key_Left" => "leftPressed",
        "Key_Right" => "rightPressed",
        "Key_Up" => "upPressed",
        "Key_Down" => "downPressed",
        "Key_Tab" => "tabPressed",
        "Key_Backtab" => "backtabPressed",
        "Key_Delete" => "deletePressed",
        "Key_Back" => "backPressed",
        "Key_Asterisk" => "asteriskPressed",
        "Key_NumberSign" => "numberSignPressed",
        "Key_0" => "digit0Pressed",
        "Key_1" => "digit1Pressed",
        "Key_2" => "digit2Pressed",
        "Key_3" => "digit3Pressed",
        "Key_4" => "digit4Pressed",
        "Key_5" => "digit5Pressed",
        "Key_6" => "digit6Pressed",
        "Key_7" => "digit7Pressed",
        "Key_8" => "digit8Pressed",
        "Key_9" => "digit9Pressed",
        _ => return None,
    })
}

fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_lose_their_type_annotations() {
        assert_eq!(
            plain_function("function label(n: int, s): string { return s + n }"),
            Some((
                "label".to_string(),
                "function label(n, s) { return s + n }".to_string()
            ))
        );
        assert_eq!(plain_function("function () {}"), None);
    }

    #[test]
    fn handlers_written_as_functions_are_called() {
        assert!(is_function_expression("(event) => { x = 1 }"));
        assert!(is_function_expression("mouse => print(mouse.x)"));
        assert!(is_function_expression("function (event) { }"));
        assert!(!is_function_expression("(a + b) * 2"));
        assert!(!is_function_expression("{ x = 1 }"));
        assert!(!is_function_expression("root.go()"));
    }

    #[test]
    fn signal_declarations_give_parameter_names() {
        assert_eq!(
            signal_declaration("signal moved(int x, real y)"),
            Some(("moved".to_string(), vec!["x".to_string(), "y".to_string()]))
        );
        assert_eq!(
            signal_declaration("signal picked(index: int)"),
            Some(("picked".to_string(), vec!["index".to_string()]))
        );
        assert_eq!(
            signal_declaration("signal done"),
            Some(("done".to_string(), Vec::new()))
        );
    }

    #[test]
    fn script_names_are_top_level_only() {
        let text = "function a() {\n    var inner = 1;\n}\nvar b = 2;\nconst c = {\n  d: 1\n};\n";
        assert_eq!(script_names(text), ["a", "b", "c"]);
    }
}
