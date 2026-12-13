//! Simulated data that changes over time. Qt Design Studio's simulated data is a QML
//! singleton (or placeholder object) whose properties a design binds to, with `Timer`s
//! that call into imported JavaScript files to change the values. This runs those objects
//! in a JavaScript engine: their property bindings, functions, imported scripts, change
//! handlers, `Component.onCompleted` and timers, against a clock the editor advances.

use std::collections::HashMap;
use std::path::PathBuf;

use boa_engine::{Context, JsValue, Source as JsSource};
use scene::placeholder::{read_script_object, ScriptObject};
use scene::{PropValue, Value};

/// One object to run: published as `name.property`, read from `text`, with imported
/// scripts found beside it in `dir`.
#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub text: String,
    pub dir: PathBuf,
}

/// The engine's own helpers: objects with bindings and change handlers, timers, the
/// clock, `console` and a few of `Qt`'s functions.
pub(crate) const PRELUDE: &str = r#"
var __states = [];
var __timers = [];
var __log = [];
var __depth = 0;
function __text(args) {
    return Array.prototype.map.call(args, function (a) {
        return typeof a === 'object' ? JSON.stringify(a) : String(a);
    }).join(' ');
}
var console = {
    log: function () { __log.push(__text(arguments)); },
    info: function () { __log.push(__text(arguments)); },
    debug: function () { __log.push(__text(arguments)); },
    warn: function () { __log.push('warning: ' + __text(arguments)); },
    error: function () { __log.push('error: ' + __text(arguments)); }
};
function __hex(v) {
    v = Math.max(0, Math.min(255, Math.round(v * 255)));
    return (v < 16 ? '0' : '') + v.toString(16);
}
function __hue(p, q, t) {
    if (t < 0) t += 1;
    if (t > 1) t -= 1;
    if (t < 1 / 6) return p + (q - p) * 6 * t;
    if (t < 1 / 2) return q;
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
    return p;
}
var Qt = {
    rgba: function (r, g, b, a) {
        if (a === undefined) a = 1;
        return '#' + (a < 1 ? __hex(a) : '') + __hex(r) + __hex(g) + __hex(b);
    },
    hsla: function (h, s, l, a) {
        var q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q;
        return Qt.rgba(__hue(p, q, h + 1 / 3), __hue(p, q, h), __hue(p, q, h - 1 / 3), a);
    },
    hsva: function (h, s, v, a) {
        var l = v * (1 - s / 2);
        var sl = (l === 0 || l === 1) ? 0 : (v - l) / Math.min(l, 1 - l);
        return Qt.hsla(h, sl, l, a);
    },
    point: function (x, y) { return { x: x, y: y }; },
    size: function (w, h) { return { width: w, height: h }; },
    rect: function (x, y, w, h) { return { x: x, y: y, width: w, height: h }; }
};
function __error(where, e) { __log.push('error: ' + where + ': ' + e); }
// A QML object: properties kept in `values`, read and written through accessors on
// `self`, so writing one breaks its binding and runs its change handler.
function __object(where) {
    var st = { where: where, self: Object.create(null), values: Object.create(null),
               bindings: Object.create(null), broken: Object.create(null),
               changed: Object.create(null) };
    __states.push(st);
    return st;
}
function __store(st, name, value) {
    var old = st.values[name];
    st.values[name] = value;
    if (old !== value && st.changed[name] && __depth < 20) {
        __depth++;
        try { st.changed[name](); } catch (e) { __error(st.where + '.' + name, e); }
        __depth--;
    }
}
function __property(st, name, initial) {
    st.values[name] = initial;
    Object.defineProperty(st.self, name, {
        enumerable: true,
        get: function () { return st.values[name]; },
        set: function (v) { st.broken[name] = true; __store(st, name, v); }
    });
}
// Recomputes bindings that no script has overwritten, until they settle.
function __refresh() {
    for (var pass = 0; pass < 8; pass++) {
        var moved = false;
        for (var i = 0; i < __states.length; i++) {
            var st = __states[i];
            for (var name in st.bindings) {
                if (st.broken[name]) continue;
                var v;
                try { v = st.bindings[name](); } catch (e) { continue; }
                if (v !== st.values[name]) { __store(st, name, v); moved = true; }
            }
        }
        if (!moved) return;
    }
}
function __timer(st, fire) {
    var t = { st: st, fire: fire, elapsed: 0, was: false };
    st.self.start = function () { st.self.running = true; };
    st.self.stop = function () { st.self.running = false; };
    st.self.restart = function () { st.self.running = true; t.was = false; };
    __timers.push(t);
}
function __trigger(t) {
    try { t.fire(); } catch (e) { __error(t.st.where + '.onTriggered', e); }
    __refresh();
}
// Moves the clock on by `ms` milliseconds, firing every timer that comes due.
function __advance(ms) {
    __refresh();
    for (var i = 0; i < __timers.length; i++) {
        var t = __timers[i], v = t.st.values;
        if (!v.running) { t.was = false; continue; }
        if (!t.was) {
            t.was = true;
            t.elapsed = 0;
            if (v.triggeredOnStart) __trigger(t);
            continue;
        }
        t.elapsed += ms;
        var interval = Math.max(1, Number(v.interval) || 1);
        var fired = 0;
        while (v.running && t.was && t.elapsed >= interval && fired < 1000) {
            t.elapsed -= interval;
            fired++;
            if (!v.repeat) __store(t.st, 'running', false);
            __trigger(t);
        }
        if (fired === 1000) t.elapsed = 0;
    }
}
function __read(st) {
    var out = {};
    for (var name in st.values) {
        var v = st.values[name];
        if (typeof v === 'number' || typeof v === 'boolean' || typeof v === 'string') out[name] = v;
    }
    return JSON.stringify(out);
}
"#;

/// A JavaScript string literal holding `text`.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `source` as the body of a function returning its value: a QML binding is either an
/// expression or a block with `return`.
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

/// Whether `source` is a constant rather than a binding: a constant that Qt or a
/// script overwrites stays overwritten.
fn is_literal(source: &str) -> bool {
    let source = source.trim();
    if source == "true" || source == "false" || source.parse::<f64>().is_ok() {
        return true;
    }
    let bytes = source.as_bytes();
    bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
        && !source[1..source.len() - 1].contains(bytes[0] as char)
}

/// A function whose body runs `body` with `scopes` (outermost first) in scope.
fn scoped(scopes: &[&str], body: &str) -> String {
    let mut out = String::from("function () { ");
    for scope in scopes {
        out.push_str(&format!("with ({scope}) {{ "));
    }
    out.push_str(body);
    for _ in scopes {
        out.push_str(" }");
    }
    out.push_str(" }");
    out
}

/// The top-level names a script declares, so its namespace can offer them.
fn script_names(text: &str) -> Vec<(String, bool)> {
    let mut names = Vec::new();
    for line in text.lines() {
        // Only lines that start at the left edge are top level, the usual layout.
        if line.starts_with(char::is_whitespace) {
            continue;
        }
        let words: Vec<&str> = line
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|w| !w.is_empty())
            .collect();
        let (is_function, name) = match words.as_slice() {
            ["function", name, ..] => (true, *name),
            ["async", "function", name, ..] => (true, *name),
            ["var" | "let" | "const", name, ..] => (false, *name),
            _ => continue,
        };
        if !names.iter().any(|(n, _)| n == name) {
            names.push((name.to_string(), is_function));
        }
    }
    names
}

/// The declared types of an object's properties, for turning values back into the
/// editor's.
struct Published {
    name: String,
    state: String,
    types: HashMap<String, String>,
}

pub struct Simulation {
    context: Context,
    published: Vec<Published>,
    timers: usize,
    messages: Vec<String>,
}

impl Simulation {
    /// Starts the objects, `None` if none of them reads as QML.
    pub fn new(sources: &[Source]) -> Option<Self> {
        let objects: Vec<(&Source, ScriptObject)> = sources
            .iter()
            .filter_map(|s| Some((s, read_script_object(&s.text)?)))
            .collect();
        if objects.is_empty() {
            return None;
        }
        let mut context = Context::default();
        context
            .runtime_limits_mut()
            .set_loop_iteration_limit(10_000_000);
        context.runtime_limits_mut().set_recursion_limit(400);
        let mut sim = Self {
            context,
            published: Vec::new(),
            timers: 0,
            messages: Vec::new(),
        };
        sim.run("prelude", PRELUDE);
        // Every object and its timers first, so they can refer to one another.
        for (index, (source, object)) in objects.iter().enumerate() {
            let state = format!("__o{index}");
            let mut code = format!(
                "var {state} = __object({where}); var {state}_scope = Object.create(null);\n",
                where = quote(&source.name)
            );
            code.push_str(&format!(
                "globalThis[{}] = {state}.self;\n",
                quote(&source.name)
            ));
            if let Some(id) = &object.id {
                code.push_str(&format!("{state}_scope[{}] = {state}.self;\n", quote(id)));
            }
            for (name, _, _) in &object.properties {
                code.push_str(&format!(
                    "__property({state}, {}, undefined);\n",
                    quote(name)
                ));
            }
            for (t, timer) in object.timers.iter().enumerate() {
                let timer_state = format!("{state}_t{t}");
                code.push_str(&format!(
                    "var {timer_state} = __object({});\n",
                    quote(&format!("{}.Timer", source.name))
                ));
                for (name, initial) in [
                    ("interval", "1000"),
                    ("running", "false"),
                    ("repeat", "false"),
                    ("triggeredOnStart", "false"),
                ] {
                    code.push_str(&format!(
                        "__property({timer_state}, {}, {initial});\n",
                        quote(name)
                    ));
                }
                if let Some(id) = &timer.id {
                    code.push_str(&format!(
                        "{state}_scope[{}] = {timer_state}.self;\n",
                        quote(id)
                    ));
                }
            }
            sim.run(&source.name, &code);
        }
        for (index, (source, object)) in objects.iter().enumerate() {
            sim.start_object(index, source, object);
        }
        sim.run("bindings", "__refresh();");
        // `Component.onCompleted` once everything holds its first value.
        for (index, (source, object)) in objects.iter().enumerate() {
            let state = format!("__o{index}");
            for (name, body) in &object.handlers {
                if name == "Component.onCompleted" {
                    let scopes = [format!("{state}_scope"), format!("{state}.self")];
                    let scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
                    sim.run(
                        &format!("{}.{name}", source.name),
                        &format!("({})(); __refresh();", scoped(&scopes, body)),
                    );
                }
            }
        }
        // The first step starts the running timers and fires their start triggers.
        sim.advance(0.);
        Some(sim)
    }

    /// Runs an object's imported scripts, functions, bindings and handlers.
    fn start_object(&mut self, index: usize, source: &Source, object: &ScriptObject) {
        let state = format!("__o{index}");
        let scope = format!("{state}_scope");
        let self_ = format!("{state}.self");
        let scopes = [scope.as_str(), self_.as_str()];
        let mut code = String::new();
        for (file, qualifier) in &object.scripts {
            let path = source.dir.join(file);
            let Ok(text) = std::fs::read_to_string(&path) else {
                self.messages.push(format!(
                    "error: {}: cannot read {}",
                    source.name,
                    path.display()
                ));
                continue;
            };
            // `.pragma library` and `.import` lines are QML's, not JavaScript.
            let body: String = text
                .lines()
                .map(|line| {
                    if line.trim_start().starts_with(".pragma")
                        || line.trim_start().starts_with(".import")
                    {
                        ""
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut exports = String::from("var __ns = Object.create(null);\n");
            for (name, is_function) in script_names(&body) {
                if is_function {
                    exports.push_str(&format!(
                        "if (typeof {name} !== 'undefined') __ns.{name} = {name};\n"
                    ));
                } else {
                    exports.push_str(&format!(
                        "Object.defineProperty(__ns, {q}, {{ enumerable: true, get: function () {{ return {name}; }}, set: function (v) {{ {name} = v; }} }});\n",
                        q = quote(&name)
                    ));
                }
            }
            let module = scoped(&scopes, &format!("{body}\n;\n{exports}return __ns;"));
            self.run(
                &format!("{}: {file}", source.name),
                &format!("{scope}[{}] = ({module})();", quote(qualifier)),
            );
        }
        for function in &object.functions {
            let Some(name) = function
                .strip_prefix("function")
                .and_then(|rest| rest.trim_start().split('(').next())
                .map(str::trim)
                .filter(|n| !n.is_empty())
            else {
                continue;
            };
            code.push_str(&format!(
                "{self_}.{name} = ({})();\n",
                scoped(&scopes, &format!("return ({function});"))
            ));
        }
        for (name, _, value) in &object.properties {
            if value.trim().is_empty() {
                continue;
            }
            if is_literal(value) {
                code.push_str(&format!("{state}.values[{}] = {value};\n", quote(name)));
            } else {
                code.push_str(&format!(
                    "{state}.bindings[{}] = {};\n",
                    quote(name),
                    scoped(&scopes, &returning(value))
                ));
            }
        }
        for (name, body) in &object.handlers {
            if let Some(property) = changed_property(name) {
                code.push_str(&format!(
                    "{state}.changed[{}] = {};\n",
                    quote(&property),
                    scoped(&scopes, body)
                ));
            }
        }
        for (t, timer) in object.timers.iter().enumerate() {
            let timer_state = format!("{state}_t{t}");
            let timer_self = format!("{timer_state}.self");
            let timer_scopes = [scope.as_str(), self_.as_str(), timer_self.as_str()];
            for (name, _, value) in &timer.properties {
                if timer.handlers.iter().any(|(h, _)| h == name) {
                    continue;
                }
                if is_literal(value) {
                    code.push_str(&format!(
                        "{timer_state}.values[{}] = {value};\n",
                        quote(name)
                    ));
                } else {
                    code.push_str(&format!(
                        "{timer_state}.bindings[{}] = {};\n",
                        quote(name),
                        scoped(&timer_scopes, &returning(value))
                    ));
                }
            }
            let fire = timer
                .handlers
                .iter()
                .find(|(name, _)| name == "onTriggered")
                .map(|(_, body)| body.as_str())
                .unwrap_or("");
            code.push_str(&format!(
                "__timer({timer_state}, {});\n",
                scoped(&timer_scopes, fire)
            ));
            for (name, body) in &timer.handlers {
                if let Some(property) = changed_property(name) {
                    code.push_str(&format!(
                        "{timer_state}.changed[{}] = {};\n",
                        quote(&property),
                        scoped(&timer_scopes, body)
                    ));
                }
            }
            self.timers += 1;
        }
        self.run(&source.name, &code);
        self.published.push(Published {
            name: source.name.clone(),
            state,
            types: object
                .properties
                .iter()
                .map(|(name, ty, _)| (name.clone(), ty.clone()))
                .collect(),
        });
    }

    fn run(&mut self, place: &str, code: &str) -> Option<JsValue> {
        match self.context.eval(JsSource::from_bytes(code)) {
            Ok(value) => Some(value),
            Err(error) => {
                self.messages.push(format!("error: {place}: {error}"));
                None
            }
        }
    }

    /// Whether any timer can change the values over time.
    pub fn has_timers(&self) -> bool {
        self.timers > 0
    }

    /// Moves the clock on by `ms` milliseconds, firing the timers that come due.
    pub fn advance(&mut self, ms: f64) {
        self.run("timers", &format!("__advance({ms});"));
    }

    /// Every object's current values, as `Name.property`.
    pub fn values(&mut self) -> HashMap<String, PropValue> {
        let mut out = HashMap::new();
        let published = std::mem::take(&mut self.published);
        for object in &published {
            let Some(json) = self
                .run(&object.name, &format!("__read({})", object.state))
                .and_then(|v| v.as_string().map(|s| s.to_std_string_escaped()))
            else {
                continue;
            };
            let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&json) else {
                continue;
            };
            for (name, value) in map {
                let ty = object.types.get(&name).map(String::as_str).unwrap_or("");
                if let Some(value) = to_prop(&name, ty, value) {
                    out.insert(format!("{}.{name}", object.name), value);
                }
            }
        }
        self.published = published;
        out
    }

    /// What the objects printed and the errors they raised since the last call.
    pub fn take_messages(&mut self) -> Vec<String> {
        if let Some(log) = self.run(
            "console",
            "var __out = JSON.stringify(__log); __log = []; __out",
        ) {
            if let Some(Ok(lines)) = log
                .as_string()
                .map(|s| serde_json::from_str::<Vec<String>>(&s.to_std_string_escaped()))
            {
                self.messages.extend(lines);
            }
        }
        std::mem::take(&mut self.messages)
    }
}

/// `onSpeedChanged` names `speed`.
fn changed_property(handler: &str) -> Option<String> {
    let rest = handler.strip_prefix("on")?.strip_suffix("Changed")?;
    let mut chars = rest.chars();
    let first = chars.next()?;
    Some(first.to_lowercase().chain(chars).collect())
}

fn to_prop(name: &str, ty: &str, value: serde_json::Value) -> Option<PropValue> {
    Some(match value {
        serde_json::Value::Number(n) => {
            let n = n.as_f64()?;
            PropValue::Number(if ty == "int" { n.trunc() } else { n })
        }
        serde_json::Value::Bool(b) => PropValue::Bool(b),
        serde_json::Value::String(s) => {
            if ty == "color" || (ty.is_empty() && name.to_lowercase().ends_with("color")) {
                if let Some(color) = Value::String(s.clone()).to_color() {
                    return Some(PropValue::Color(color));
                }
            }
            PropValue::String(s)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str, text: &str, dir: &std::path::Path) -> Source {
        Source {
            name: name.into(),
            text: text.into(),
            dir: dir.to_path_buf(),
        }
    }

    #[test]
    fn timers_call_imported_scripts_and_bindings_follow() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("simulation.js"),
            ".pragma library\n\nvar steps = 0\n\nfunction speedTimer() {\n    steps += 1\n    Values.speed = Values.speed + 2\n    if (Values.speed >= 10)\n        Values.speed = 0\n}\n",
        )
        .unwrap();
        let text = "pragma Singleton\nimport QtQuick\nimport \"simulation.js\" as JS\n\nQtObject {\n    id: values\n    property real speed: 4\n    property string label: speed + \" km/h\"\n    property color tint: speed > 5 ? \"#ff0000\" : Qt.rgba(0, 1, 0, 1)\n    property int ticks: 0\n    property int completed: 0\n    Component.onCompleted: completed = 1\n    onSpeedChanged: ticks++\n    property Timer speedTimer: Timer {\n        running: true\n        repeat: true\n        interval: 100\n        onTriggered: JS.speedTimer()\n    }\n}\n";
        let mut sim = Simulation::new(&[source("Values", text, dir.path())]).unwrap();
        assert!(sim.has_timers());
        let values = sim.values();
        assert_eq!(values["Values.speed"], PropValue::Number(4.));
        assert_eq!(values["Values.label"], PropValue::String("4 km/h".into()));
        assert_eq!(
            values["Values.tint"],
            PropValue::Color(scene::Rgba::rgb(0x00ff00))
        );
        assert_eq!(values["Values.completed"], PropValue::Number(1.));
        assert_eq!(sim.take_messages(), Vec::<String>::new());

        sim.advance(250.);
        let values = sim.values();
        assert_eq!(values["Values.speed"], PropValue::Number(8.));
        assert_eq!(values["Values.label"], PropValue::String("8 km/h".into()));
        assert_eq!(
            values["Values.tint"],
            PropValue::Color(scene::Rgba::rgb(0xff0000))
        );
        assert_eq!(values["Values.ticks"], PropValue::Number(2.));
        sim.advance(100.);
        assert_eq!(sim.values()["Values.speed"], PropValue::Number(0.));
    }

    #[test]
    fn timers_stop_start_and_report_errors() {
        let dir = tempfile::tempdir().unwrap();
        let text = "QtObject {\n    property int count: 0\n    function bump(by) { count += by; console.log(\"count\", count) }\n    property list<QtObject> timers: [\n        Timer {\n            id: once\n            interval: 50\n            triggeredOnStart: true\n            running: true\n            onTriggered: { bump(1); if (count >= 3) once.stop() }\n        },\n        Timer {\n            interval: 10\n            running: count >= 3\n            onTriggered: missing.call()\n        }\n    ]\n}\n";
        let mut sim = Simulation::new(&[source("Data", text, dir.path())]).unwrap();
        // Fired on start, not yet repeated: Timer's repeat is false.
        assert_eq!(sim.values()["Data.count"], PropValue::Number(1.));
        sim.advance(500.);
        assert_eq!(sim.values()["Data.count"], PropValue::Number(2.));
        assert_eq!(sim.take_messages(), ["count 1", "count 2"]);
        // A running binding starts the timer once its condition holds.
        sim.run("test", "__o0.self.bump(1);");
        sim.advance(0.);
        sim.advance(20.);
        let messages = sim.take_messages();
        assert_eq!(messages[0], "count 3");
        assert!(
            messages[1].starts_with("error: Data.Timer.onTriggered: ReferenceError"),
            "{messages:?}"
        );
    }
}
