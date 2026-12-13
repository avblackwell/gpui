//! List models: `ListModel { ListElement { name: "Apple"; cost: 2.45 } ... }`. Each element
//! is a list of roles and their values as expression source. Views such as ListView show
//! one delegate per element, with the element's roles in scope.

use crate::qml::syntax::{Member, MemberKind, Node, Object, Value};

/// One `ListElement`: its roles and their values as expression source, in file order.
pub type ListElement = Vec<(String, String)>;

/// The QML type of a list model.
pub const LIST_MODEL: &str = "ListModel";

/// The types that show a model through a `delegate`.
pub const VIEWS: &[&str] = &["ListView", "GridView", "PathView", "Repeater"];

pub fn is_view(type_name: &str) -> bool {
    VIEWS.contains(&type_name)
}

/// The roles used by `elements`, in the order they first appear.
pub fn roles(elements: &[ListElement]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for element in elements {
        for (role, _) in element {
            if !out.contains(role) {
                out.push(role.clone());
            }
        }
    }
    out
}

/// Whether `name` can be a role: a lowercase letter or `_`, then letters, digits or `_`.
pub fn valid_role(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !matches!(name, "id" | "index" | "model" | "modelData")
}

/// The source of a value typed into the list model editor: numbers, `true`, `false` and
/// quoted text stay as they are; anything else becomes a string.
pub fn value_source(text: &str) -> String {
    let text = text.trim();
    let quoted = text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')));
    if quoted || matches!(text, "true" | "false") || text.parse::<f64>().is_ok() {
        text.to_string()
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// What the editor shows for a value's source: strings without their quotes.
pub fn value_text(source: &str) -> String {
    let s = source.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        s.to_string()
    }
}

/// `ListElement { ... }` as text, starting at column 0, its roles one level in.
pub(crate) fn write_element(element: &ListElement) -> String {
    let mut out = String::from("ListElement {\n");
    for (role, value) in element {
        out.push_str(&format!("{}{role}: {value}\n", crate::qml::INDENT));
    }
    out.push('}');
    out
}

/// A `ListElement` object, if it holds only plain role values.
pub(crate) fn read_element(object: &Object<'_>) -> Option<ListElement> {
    if object.type_name != "ListElement" {
        return None;
    }
    let mut element = ListElement::new();
    for node in &object.nodes {
        match node {
            Node::Blank | Node::Comment { .. } => {}
            Node::Member(Member {
                kind:
                    MemberKind::Property {
                        name,
                        value: Value::Expr(raw),
                    },
                ..
            }) if !name.contains('.') => element.push((name.to_string(), raw.trim().to_string())),
            _ => return None,
        }
    }
    Some(element)
}

/// The elements of a `ListModel { ... }` object, if it holds only plain elements.
pub(crate) fn read_model(object: &Object<'_>) -> Option<Vec<ListElement>> {
    if object.type_name != LIST_MODEL {
        return None;
    }
    let mut elements = Vec::new();
    for node in &object.nodes {
        match node {
            Node::Blank | Node::Comment { .. } => {}
            Node::Member(Member {
                kind: MemberKind::Object(child),
                ..
            }) => elements.push(read_element(child)?),
            Node::Member(Member {
                kind: MemberKind::Property { name: "id", .. },
                ..
            }) => {}
            _ => return None,
        }
    }
    Some(elements)
}
