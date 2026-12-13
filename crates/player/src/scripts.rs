//! Functions from a file's imported JavaScript, for the canvas: `text: Logic.label(3)`
//! with `import "logic.js" as Logic` shows what `label(3)` returns. Each script runs once
//! in an engine of its own, again when the file changes, and each call's result is kept.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use boa_engine::{Context, Source as JsSource};
use scene::Value;

struct Loaded {
    modified: Option<SystemTime>,
    /// `None` when the script does not run.
    context: Option<Context>,
    results: HashMap<(String, String), Value>,
}

thread_local! {
    // Never dropped: the engines' memory is the thread's own, and is gone by the time a
    // thread's locals are dropped.
    static SCRIPTS: std::mem::ManuallyDrop<RefCell<HashMap<PathBuf, Loaded>>> =
        std::mem::ManuallyDrop::new(RefCell::new(HashMap::new()));
}

/// Runs `function` of the script at `path` with `args`. `None` if the script cannot be
/// read or run, or has no such function.
pub fn call(path: &Path, function: &str, args: &[Value]) -> Option<Value> {
    if !function
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    {
        return None;
    }
    let modified = scene::files::modified(path);
    SCRIPTS.with(|scripts| {
        let mut scripts = scripts.borrow_mut();
        let stale = scripts
            .get(path)
            .is_none_or(|loaded| loaded.modified != modified);
        if stale {
            let context = scene::files::read_to_string(path)
                .ok()
                .and_then(|t| start(&t));
            scripts.insert(
                path.to_path_buf(),
                Loaded {
                    modified,
                    context,
                    results: HashMap::new(),
                },
            );
        }
        let loaded = scripts.get_mut(path)?;
        let json = serde_json::Value::Array(args.iter().map(to_json).collect()).to_string();
        let key = (function.to_string(), json);
        if let Some(value) = loaded.results.get(&key) {
            return Some(value.clone());
        }
        let context = loaded.context.as_mut()?;
        let code = format!(
            "(function () {{ if (typeof {function} !== 'function') return '\"__missing\"'; \
             var r = {function}.apply(null, JSON.parse({args})); \
             return r === undefined ? 'null' : JSON.stringify(r); }})()",
            args = serde_json::Value::String(key.1.clone()),
        );
        let out = context.eval(JsSource::from_bytes(&code)).ok()?;
        let text = out.as_string()?.to_std_string_escaped();
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        if json.as_str() == Some("__missing") {
            return None;
        }
        let value = from_json(json);
        loaded.results.insert(key, value.clone());
        Some(value)
    })
}

/// An engine with the script's top level run, or `None` if it throws.
fn start(text: &str) -> Option<Context> {
    let mut context = Context::default();
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(1_000_000);
    context.runtime_limits_mut().set_recursion_limit(400);
    context.eval(JsSource::from_bytes(PRELUDE)).ok()?;
    // `.pragma library` and `.import` lines are QML's, not JavaScript.
    let body: String = text
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with(".pragma") || trimmed.starts_with(".import") {
                ""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    context.eval(JsSource::from_bytes(&body)).ok()?;
    Some(context)
}

fn to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::String(_) | Value::Color(_) | Value::Enum(_) => {
            serde_json::Value::String(value.to_text())
        }
        Value::Array(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        _ => serde_json::Value::Null,
    }
}

fn from_json(json: serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Undefined,
        serde_json::Value::Bool(b) => Value::Bool(b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(s) => Value::String(s),
        serde_json::Value::Array(items) => Value::Array(items.into_iter().map(from_json).collect()),
        serde_json::Value::Object(_) => Value::Undefined,
    }
}

/// The engine's own helpers: objects with bindings and change handlers, timers, the
/// clock, `console` and a few of `Qt`'s functions.
pub const PRELUDE: &str = r#"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_functions_return_their_values() {
        let dir = std::env::temp_dir().join(format!("scripts-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("logic.js");
        std::fs::write(
            &path,
            ".pragma library\n\nfunction label(n) { return \"Item \" + n }\nfunction total(a) { var s = 0; for (var i = 0; i < a.length; i++) s += a[i]; return s }\nfunction tint() { return Qt.rgba(1, 0, 0, 1) }\nfunction spin() { while (true) {} }\n",
        )
        .unwrap();
        assert_eq!(
            call(&path, "label", &[Value::Number(3.)]),
            Some(Value::String("Item 3".into()))
        );
        assert_eq!(
            call(
                &path,
                "total",
                &[Value::Array(vec![Value::Number(1.), Value::Number(2.)])]
            ),
            Some(Value::Number(3.))
        );
        assert_eq!(
            call(&path, "tint", &[]),
            Some(Value::String("#ff0000".into()))
        );
        assert_eq!(call(&path, "missing", &[]), None);
        assert_eq!(call(&path, "spin", &[]), None);
        assert_eq!(call(&dir.join("none.js"), "label", &[]), None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
