//! Placeholder data: values from QML files outside the open file, so a design renders
//! without its real backend. Qt Design Studio reads `dummydata/<name>.qml` as an object
//! named `<name>` (often a ListModel a view's `model` names), `dummydata/context/<file>.qml`
//! as a `DummyContextObject` whose `parent` stands in for the root's missing parent, and
//! QML singletons listed in a `qmldir` as simulated data. This module reads such files;
//! the editor publishes what they hold as document globals and placeholder models.

use std::collections::HashMap;

use crate::list_model::{read_model, ListElement};
use crate::logic::CustomProperty;
use crate::qml::syntax::{parse, Member, MemberKind, Node, Object, Value as Syntax};
use crate::{Evaluator, PropValue, SceneDocument, Value};

/// What one placeholder file holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectData {
    /// The root object's type, such as `ListModel` or `QtObject`.
    pub type_name: String,
    /// The elements, when the root is a ListModel.
    pub model: Option<Vec<ListElement>>,
    /// The root's properties and their values, in file order.
    pub values: Vec<(String, PropValue)>,
}

fn to_prop(value: Value) -> Option<PropValue> {
    Some(match value {
        Value::Number(n) => PropValue::Number(n),
        Value::Bool(b) => PropValue::Bool(b),
        Value::String(s) => PropValue::String(s),
        Value::Color(c) => PropValue::Color(c),
        Value::Enum(e) => PropValue::Enum(e),
        _ => return None,
    })
}

/// The properties an object sets, `property` declarations and plain `name: value` alike,
/// each evaluated in order with the earlier ones in scope.
fn object_values(object: &Object<'_>) -> Vec<(String, PropValue)> {
    object_values_in(object, None, &HashMap::new())
}

/// The values of an object's properties, and of its enums as `Enum.Key`. Properties may
/// read one another in any order, the object's own values as `name.property` when it is
/// the singleton `name`, and the `outside` values, such as other singletons.
fn object_values_in(
    object: &Object<'_>,
    name: Option<&str>,
    outside: &HashMap<String, PropValue>,
) -> Vec<(String, PropValue)> {
    let mut scope = SceneDocument::new("Item", "placeholder");
    let mut members: Vec<(String, String, String)> = Vec::new();
    let mut enums: Vec<(String, PropValue)> = Vec::new();
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        match &member.kind {
            MemberKind::Property {
                name,
                value: Syntax::Expr(raw),
            } if *name != "id" => {
                members.push((name.to_string(), raw.trim().to_string(), String::new()))
            }
            MemberKind::Other => {
                if let Some(values) = enum_values(member.text) {
                    enums.extend(values);
                    continue;
                }
                if let Some(CustomProperty {
                    name,
                    value: Some(expr),
                    type_name,
                    ..
                }) = CustomProperty::parse(member.text)
                {
                    members.push((name, expr.source, type_name));
                }
            }
            _ => {}
        }
    }
    let mut known: HashMap<String, PropValue> = enums.iter().cloned().collect();
    let mut out: Vec<(String, PropValue)> = Vec::new();
    // Again until nothing changes, so a property may read one declared after it.
    for _ in 0..4 {
        let mut changed = false;
        for (prop, source, type_name) in &members {
            let mut globals = outside.clone();
            globals.extend(known.iter().map(|(k, v)| (k.clone(), v.clone())));
            if let Some(name) = name {
                globals.extend(known.iter().map(|(k, v)| (format!("{name}.{k}"), v.clone())));
            }
            scope.set_globals(std::sync::Arc::new(globals));
            let mut value = Evaluator::new(&scope, None).eval(scope.root(), source);
            // A `color` property holds a color, though written as a string.
            if type_name == "color" || prop.to_lowercase().ends_with("color") {
                if let Some(color) = value.to_color() {
                    value = Value::Color(color);
                }
            }
            let value = to_prop(value);
            if known.get(prop) != value.as_ref() {
                changed = true;
                match value {
                    Some(value) => known.insert(prop.clone(), value),
                    None => known.remove(prop),
                };
            }
        }
        if !changed {
            break;
        }
    }
    for (prop, _, _) in &members {
        if let Some(value) = known.get(prop) {
            out.push((prop.clone(), value.clone()));
        }
    }
    out.extend(enums);
    out
}

/// `enum Name { A, B = 5, C }` as `Name.A` = 0, `Name.B` = 5, `Name.C` = 6.
fn enum_values(text: &str) -> Option<Vec<(String, PropValue)>> {
    let rest = text.trim().strip_prefix("enum")?;
    let (name, body) = rest.split_once('{')?;
    let name = name.trim();
    let body = body.rsplit_once('}')?.0;
    let mut next = 0i64;
    let mut out = Vec::new();
    for key in body.split(',').map(str::trim).filter(|k| !k.is_empty()) {
        let (key, value) = match key.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim().parse().ok()?),
            None => (key, next),
        };
        out.push((format!("{name}.{key}"), PropValue::Int(value)));
        next = value + 1;
    }
    Some(out)
}

/// Reads a singleton file named `name`, whose values may read `outside` ones, such as
/// other singletons. `None` if it is not QML.
pub fn read_singleton_file(
    text: &str,
    name: &str,
    outside: &HashMap<String, PropValue>,
) -> Option<Vec<(String, PropValue)>> {
    let file = parse(text).ok()?;
    Some(object_values_in(&file.root, Some(name), outside))
}

/// Reads a placeholder or singleton file. `None` if it is not QML.
pub fn read_object_file(text: &str) -> Option<ObjectData> {
    let file = parse(text).ok()?;
    let root = &file.root;
    Some(ObjectData {
        type_name: root.type_name.to_string(),
        model: read_model(root),
        values: object_values(root),
    })
}

/// The values a `dummydata/context` file gives the root's parent, as `parent.width` and
/// so on.
pub fn read_context_file(text: &str) -> Vec<(String, PropValue)> {
    let Ok(file) = parse(text) else {
        return Vec::new();
    };
    file.root
        .nodes
        .iter()
        .find_map(|node| match node {
            Node::Member(member) => match &member.kind {
                MemberKind::Property {
                    name: "parent",
                    value: Syntax::Object(parent),
                } => Some(object_values(parent)),
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .map(|(name, value)| (format!("parent.{name}"), value))
        .collect()
}

/// The singletons a `qmldir` lists: `singleton Name 1.0 File.qml` gives `(Name, File.qml)`.
pub fn qmldir_singletons(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            if words.next()? != "singleton" {
                return None;
            }
            let name = words.next()?.to_string();
            let file = words.last()?.to_string();
            file.ends_with(".qml").then_some((name, file))
        })
        .collect()
}

/// A `QtObject` to run as simulated data: what a singleton or placeholder file declares,
/// as JavaScript source for an engine to run, so timers and imported JavaScript files can
/// change its values over time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptObject {
    /// The root's `id`, which its code may use as well as the singleton's name.
    pub id: Option<String>,
    /// `import "file.js" as Qualifier`, as `(file, qualifier)`.
    pub scripts: Vec<(String, String)>,
    /// Properties in file order: name, declared type (empty when only set) and source.
    pub properties: Vec<(String, String, String)>,
    /// `function name(...) { ... }` members, verbatim.
    pub functions: Vec<String>,
    /// `signal name(type arg, ...)` declarations, verbatim.
    pub signals: Vec<String>,
    /// Handlers such as `Component.onCompleted` or `onSpeedChanged`, with their source.
    pub handlers: Vec<(String, String)>,
    /// The timers it holds, as nested objects or in properties.
    pub timers: Vec<ScriptObject>,
    /// `Behavior on x { NumberAnimation { ... } }` and animations set on a property,
    /// `NumberAnimation on x { ... }`: the property and the animation.
    pub on_animations: Vec<OnAnimation>,
}

/// An animation written on a property: `NumberAnimation on x { ... }` runs on `x`, and
/// `Behavior on x { ... }` runs whenever `x` changes.
#[derive(Clone, Debug, PartialEq)]
pub struct OnAnimation {
    /// Whether it is a `Behavior` rather than an animation that runs by itself.
    pub behavior: bool,
    pub property: String,
    pub animation: AnimationSpec,
}

/// An animation object as written: its type, properties (as source), handlers and child
/// animations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationSpec {
    pub type_name: String,
    pub properties: Vec<(String, String)>,
    pub handlers: Vec<(String, String)>,
    pub children: Vec<AnimationSpec>,
}

impl AnimationSpec {
    /// The source of a property set on it, such as `duration`.
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, source)| source.as_str())
    }

    fn read(object: &Object<'_>) -> Self {
        let mut out = AnimationSpec {
            type_name: object
                .type_name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_string(),
            ..Default::default()
        };
        for node in &object.nodes {
            let Node::Member(member) = node else { continue };
            match &member.kind {
                MemberKind::Property {
                    name,
                    value: Syntax::Expr(raw),
                } => {
                    let entry = (name.to_string(), raw.trim().to_string());
                    if is_handler(name) {
                        out.handlers.push(entry);
                    } else {
                        out.properties.push(entry);
                    }
                }
                MemberKind::Group { name, nodes } => {
                    for node in nodes {
                        if let Node::Member(Member {
                            kind:
                                MemberKind::Property {
                                    name: inner,
                                    value: Syntax::Expr(raw),
                                },
                            ..
                        }) = node
                        {
                            out.properties
                                .push((format!("{name}.{inner}"), raw.trim().to_string()));
                        }
                    }
                }
                MemberKind::Object(child) => out.children.push(AnimationSpec::read(child)),
                _ => {}
            }
        }
        out
    }
}

/// `Type on property { ... }`: the type, the property and the body's object.
fn read_on(text: &str) -> Option<OnAnimation> {
    let mut words = text.split_whitespace();
    let type_name = words.next()?;
    if words.next()? != "on" {
        return None;
    }
    let rest = text.split_once(" on ")?.1.trim_start();
    let open = rest.find('{')?;
    let property = rest[..open].trim().to_string();
    let body = &rest[open..];
    let source = format!("{type_name} {body}");
    let file = parse(&source).ok()?;
    let behavior = type_name.rsplit('.').next() == Some("Behavior");
    let animation = if behavior {
        file.root.nodes.iter().find_map(|node| match node {
            Node::Member(Member {
                kind: MemberKind::Object(child),
                ..
            }) => Some(AnimationSpec::read(child)),
            _ => None,
        })?
    } else {
        AnimationSpec::read(&file.root)
    };
    Some(OnAnimation {
        behavior,
        property,
        animation,
    })
}

impl ScriptObject {
    /// The value of a property set on this object, such as a timer's `interval`.
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, _, source)| source.as_str())
    }
}

fn is_handler(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    last.len() > 2
        && last.starts_with("on")
        && last[2..].starts_with(|c: char| c.is_ascii_uppercase())
}

pub(crate) fn script_object(object: &Object<'_>, out: &mut ScriptObject) {
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        match &member.kind {
            MemberKind::Property {
                name: "id",
                value: Syntax::Expr(raw),
            } => out.id = Some(raw.trim().to_string()),
            MemberKind::Property {
                name,
                value: Syntax::Expr(raw),
            } => {
                let entry = (name.to_string(), raw.trim().to_string());
                if is_handler(name) {
                    out.handlers.push(entry);
                } else {
                    out.properties.push((entry.0, String::new(), entry.1));
                }
            }
            MemberKind::Property {
                value: Syntax::Object(child),
                ..
            }
            | MemberKind::Object(child) => script_child(child, out),
            MemberKind::Property {
                value: Syntax::Array(nodes),
                ..
            } => {
                for node in nodes {
                    if let Node::Member(Member {
                        kind: MemberKind::Object(child),
                        ..
                    }) = node
                    {
                        script_child(child, out);
                    }
                }
            }
            MemberKind::Group { name, nodes } => {
                // `Component { onCompleted: ... }` is rare; `font { ... }` is not a value
                // simulated data has, so only handlers are kept.
                for node in nodes {
                    if let Node::Member(Member {
                        kind:
                            MemberKind::Property {
                                name: inner,
                                value: Syntax::Expr(raw),
                            },
                        ..
                    }) = node
                    {
                        if is_handler(inner) {
                            out.handlers
                                .push((format!("{name}.{inner}"), raw.trim().to_string()));
                        }
                    }
                }
            }
            MemberKind::Other => {
                let text = member.text.trim();
                if text.starts_with("function ") {
                    out.functions.push(text.to_string());
                } else if text.starts_with("signal ") {
                    out.signals.push(text.to_string());
                } else if let Some(on) = read_on(text) {
                    out.on_animations.push(on);
                } else if let Some(property) = CustomProperty::parse(text) {
                    let source = property.value.map(|e| e.source).unwrap_or_default();
                    // `property Timer tick: Timer { ... }` holds an object.
                    let object = source
                        .split_once('{')
                        .filter(|(head, _)| {
                            let head = head.trim();
                            !head.is_empty()
                                && head.starts_with(|c: char| c.is_ascii_uppercase())
                                && head.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
                        })
                        .and_then(|_| parse(&source).ok());
                    let list = source.trim_start().starts_with('[').then(|| {
                        let mut held = ScriptObject::default();
                        if let Ok(file) = parse(&format!("QtObject {{ held: {source} }}")) {
                            script_object(&file.root, &mut held);
                        }
                        held.timers
                    });
                    match (object, list) {
                        (Some(file), _) => script_child(&file.root, out),
                        (None, Some(timers)) if !timers.is_empty() => out.timers.extend(timers),
                        _ => out
                            .properties
                            .push((property.name, property.type_name, source)),
                    }
                }
            }
        }
    }
}

fn script_child(child: &Object<'_>, out: &mut ScriptObject) {
    if child.type_name.rsplit('.').next() == Some("Timer") {
        let mut timer = ScriptObject::default();
        script_object(child, &mut timer);
        out.timers.push(timer);
    }
}

/// `import "file.js" as Name` lines in a file's header.
pub(crate) fn script_imports(header: &str) -> Vec<(String, String)> {
    header
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("import")?.trim_start();
            let rest = rest.strip_prefix('"')?;
            let (file, rest) = rest.split_once('"')?;
            let name = rest.trim().strip_prefix("as")?.trim().trim_end_matches(';');
            (file.ends_with(".js") || file.ends_with(".mjs"))
                .then(|| (file.to_string(), name.trim().to_string()))
        })
        .collect()
}

/// Reads a singleton or placeholder object as code to run. `None` if it is not QML.
pub fn read_script_object(text: &str) -> Option<ScriptObject> {
    let file = parse(text).ok()?;
    let mut out = ScriptObject {
        scripts: script_imports(file.header),
        ..Default::default()
    };
    script_object(&file.root, &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_give_models_values_and_context() {
        let model = read_object_file(
            "import QtQuick\n\nListModel {\n    ListElement { name: \"Ariane\"; age: 30 }\n    ListElement { name: \"Bella\"; age: 22 }\n}\n",
        )
        .unwrap();
        assert_eq!(model.type_name, "ListModel");
        assert_eq!(model.model.unwrap().len(), 2);

        let data = read_object_file(
            "pragma Singleton\nimport QtQuick\n\nQtObject {\n    id: data\n    property real speed: 42\n    property string label: \"km/h\"\n    readonly property real double: speed * 2\n    property color tint: \"#ff0000\"\n}\n",
        )
        .unwrap();
        assert_eq!(
            data.values,
            [
                ("speed".to_string(), PropValue::Number(42.)),
                ("label".to_string(), PropValue::String("km/h".into())),
                ("double".to_string(), PropValue::Number(84.)),
                (
                    "tint".to_string(),
                    PropValue::Color(crate::Rgba::rgb(0xff0000))
                ),
            ]
        );

        let context = read_context_file(
            "import QtQuick\nimport QmlDesigner\n\nDummyContextObject {\n    parent: Item {\n        width: 640\n        height: 300\n    }\n}\n",
        );
        assert_eq!(
            context,
            [
                ("parent.width".to_string(), PropValue::Number(640.)),
                ("parent.height".to_string(), PropValue::Number(300.)),
            ]
        );

        assert_eq!(
            qmldir_singletons(
                "module Data\nsingleton Values 1.0 Values.qml\nButton 1.0 Button.qml\n"
            ),
            [("Values".to_string(), "Values.qml".to_string())]
        );
    }

    #[test]
    fn script_objects_keep_code_timers_and_imports() {
        let text = "pragma Singleton\nimport QtQuick\nimport \"simulation.js\" as JS\n\nQtObject {\n    id: values\n    property real speed: 0\n    property string label: \"km/h\"\n    readonly property real double: speed * 2\n    function reset() { speed = 0 }\n    Component.onCompleted: reset()\n    onSpeedChanged: console.log(speed)\n    property Timer tick: Timer {\n        id: tick\n        interval: 10\n        running: true\n        repeat: true\n        onTriggered: JS.step()\n    }\n    property list<QtObject> more: [\n        Timer { interval: 500; onTriggered: values.label = \"mph\" }\n    ]\n}\n";
        let object = read_script_object(text).unwrap();
        assert_eq!(object.id.as_deref(), Some("values"));
        assert_eq!(
            object.scripts,
            [("simulation.js".to_string(), "JS".to_string())]
        );
        assert_eq!(
            object.properties,
            [
                ("speed".to_string(), "real".to_string(), "0".to_string()),
                (
                    "label".to_string(),
                    "string".to_string(),
                    "\"km/h\"".to_string()
                ),
                (
                    "double".to_string(),
                    "real".to_string(),
                    "speed * 2".to_string()
                ),
            ]
        );
        assert_eq!(object.functions, ["function reset() { speed = 0 }"]);
        assert_eq!(
            object.handlers,
            [
                ("Component.onCompleted".to_string(), "reset()".to_string()),
                (
                    "onSpeedChanged".to_string(),
                    "console.log(speed)".to_string()
                ),
            ]
        );
        assert_eq!(object.timers.len(), 2);
        assert_eq!(object.timers[0].id.as_deref(), Some("tick"));
        assert_eq!(object.timers[0].property("interval"), Some("10"));
        assert_eq!(
            object.timers[0].handlers,
            [("onTriggered".to_string(), "JS.step()".to_string())]
        );
        assert_eq!(object.timers[1].property("interval"), Some("500"));
    }
}
