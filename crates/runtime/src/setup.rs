//! The code that makes a document's objects in the engine: the file's own, and those of
//! each part made while it runs (see [`crate::instances`]).

use std::collections::HashMap;

use scene::{ConnectionTarget, Evaluator, ItemId, PropValue, SceneDocument};

use crate::{
    builtin_params, capitalized, handler_body, plain_function, quote, returning, signal_declaration,
};

fn short(type_name: &str) -> &str {
    type_name.rsplit('.').next().unwrap_or(type_name)
}

/// The code that makes `items` of `doc` as objects at the indexes `index` gives, with
/// their functions, signals, handlers, `Connections` and the bindings the evaluator
/// cannot work out, and the code to run once they are all made (`Component.onCompleted`).
/// `instance` is the instance they are part of, if any. `words` are names that send a
/// binding to the engine; the items' functions are added to them.
pub(crate) fn objects_code(
    doc: &SceneDocument,
    items: &[ItemId],
    index: &HashMap<ItemId, usize>,
    instance: Option<u32>,
    words: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> (String, String) {
    let inst = instance.map_or("null".to_string(), |n| n.to_string());
    let scripts: Vec<_> = items.iter().map(|id| doc.item_script(*id)).collect();
    let mut code = String::new();
    let mut ready = String::new();
    // Objects, then their members, so code can name any of them.
    for id in items {
        let i = index[id];
        let item = doc.item(*id).expect("listed");
        code.push_str(&format!(
            "__object({i}, {}, {}, null, {inst});\n",
            quote(&item.type_name),
            quote(&item.name)
        ));
    }
    // `Component { id: card ... }` objects, which make items from code.
    for (name, _) in doc.components() {
        code.push_str(&format!("__componentId({}, {inst});\n", quote(&name)));
    }
    for (i, id) in items.iter().enumerate() {
        let item = doc.item(*id).expect("listed");
        if scene::animation::is_animation(item.type_name.rsplit('.').next().unwrap_or("")) {
            code.push_str(&format!("__animation({i});\n"));
        }
    }
    let mut params: HashMap<(usize, String), String> = HashMap::new();
    for (pos, script) in scripts.iter().enumerate() {
        let i = index[&items[pos]];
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
                    words.push(name);
                }
                None => warnings.push(format!("warning: cannot read {text}")),
            }
        }
    }
    let mut completed = String::new();
    for (pos, id) in items.iter().enumerate() {
        let i = index[id];
        let item = doc.item(*id).expect("listed");
        if short(&item.type_name) == "StackView" {
            ready.push_str(&format!(
                "__stackSetup({i}, {});\n",
                doc.slot(*id, "initialItem").is_some()
            ));
        }
        let label = if item.name.is_empty() {
            item.type_name.clone()
        } else {
            item.name.clone()
        };
        for (name, source) in &scripts[pos].handlers {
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
                Some((group, handler)) if group.starts_with(|c: char| c.is_ascii_lowercase()) => {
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
                ConnectionTarget::Expr(source) if source.trim().is_empty() => "parent".to_string(),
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
        source
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|w| !w.is_empty())
            .any(|w| words.iter().any(|f| f == w) || lists.contains(&w))
    };
    for id in items {
        let i = index[id];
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
    ready.push_str(&completed);
    (code, ready)
}
