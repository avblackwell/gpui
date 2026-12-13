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
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    SCRIPTS.with(|scripts| {
        let mut scripts = scripts.borrow_mut();
        let stale = scripts
            .get(path)
            .is_none_or(|loaded| loaded.modified != modified);
        if stale {
            let context = std::fs::read_to_string(path).ok().and_then(|t| start(&t));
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
    context
        .eval(JsSource::from_bytes(crate::simulation::PRELUDE))
        .ok()?;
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
