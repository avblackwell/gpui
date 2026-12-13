//! Placeholder data: values from QML files outside the open file, so a design renders
//! without its real backend. Qt Design Studio reads `dummydata/<name>.qml` as an object
//! named `<name>` (often a ListModel a view's `model` names), `dummydata/context/<file>.qml`
//! as a `DummyContextObject` whose `parent` stands in for the root's missing parent, and
//! QML singletons listed in a `qmldir` as simulated data. This module reads such files;
//! the editor publishes what they hold as document globals and placeholder models.

use std::collections::HashMap;

use crate::list_model::{read_model, ListElement};
use crate::logic::CustomProperty;
use crate::qml::syntax::{parse, MemberKind, Node, Object, Value as Syntax};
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
    let mut scope = SceneDocument::new("Item", "placeholder");
    let mut known: HashMap<String, PropValue> = HashMap::new();
    let mut out = Vec::new();
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        let (name, source, type_name) = match &member.kind {
            MemberKind::Property {
                name,
                value: Syntax::Expr(raw),
            } if *name != "id" => (name.to_string(), raw.trim().to_string(), String::new()),
            MemberKind::Other => match CustomProperty::parse(member.text) {
                Some(CustomProperty {
                    name,
                    value: Some(expr),
                    type_name,
                    ..
                }) => (name, expr.source, type_name),
                _ => continue,
            },
            _ => continue,
        };
        scope.set_globals(std::sync::Arc::new(known.clone()));
        let mut value = Evaluator::new(&scope, None).eval(scope.root(), &source);
        // A `color` property holds a color, though written as a string.
        if type_name == "color" || name.to_lowercase().ends_with("color") {
            if let Some(color) = value.to_color() {
                value = Value::Color(color);
            }
        }
        if let Some(value) = to_prop(value) {
            known.insert(name.clone(), value.clone());
            out.push((name, value));
        }
    }
    out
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
}
