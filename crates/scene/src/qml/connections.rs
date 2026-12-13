//! `Connections` objects: reading them into [`Connection`]s and writing edited ones.
//!
//! ```qml
//! Connections {
//!     id: connections
//!     target: button
//!     function onClicked() { root.state = "pressed" }
//! }
//! ```
//!
//! Both handler forms are read, `function onClicked() { ... }` and the older
//! `onClicked: ...`. An edited connection is written in the function form. Objects with
//! anything else inside (comments, other properties) are kept as text.

use super::syntax::{MemberKind, Node, Object, Value};
use super::write::INDENT;
use crate::{signal_of, Connection, ConnectionId, ConnectionTarget, Handler};

pub(crate) fn is_connections(type_name: &str) -> bool {
    type_name.rsplit('.').next() == Some("Connections")
}

/// The connection an object describes, with its target as written. `None` if it holds
/// anything the model does not cover.
pub(crate) fn read_connection(object: &Object<'_>, id: ConnectionId) -> Option<Connection> {
    let mut connection = Connection {
        id,
        name: None,
        target: ConnectionTarget::Expr(String::new()),
        handlers: Vec::new(),
    };
    let mut has_target = false;
    for node in &object.nodes {
        let member = match node {
            Node::Blank => continue,
            Node::Comment { .. } => return None,
            Node::Member(member) => member,
        };
        match &member.kind {
            MemberKind::Property {
                name: "id",
                value: Value::Expr(raw),
            } => connection.name = Some(raw.trim().to_string()),
            MemberKind::Property {
                name: "target",
                value: Value::Expr(raw),
            } => {
                connection.target = ConnectionTarget::Expr(raw.trim().to_string());
                has_target = true;
            }
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } => {
                let signal = signal_of(name)?;
                let raw = raw.trim();
                let body = match raw.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
                    Some(inner) => normalize(inner),
                    None => normalize(raw),
                };
                connection.handlers.push(Handler {
                    signal,
                    params: String::new(),
                    body,
                });
            }
            MemberKind::Other => connection.handlers.push(read_function(member.text)?),
            _ => return None,
        }
    }
    has_target.then_some(connection)
}

/// `function onClicked(mouse) { ... }`.
fn read_function(text: &str) -> Option<Handler> {
    let rest = text.trim().strip_prefix("function")?.trim_start();
    let open = rest.find('(')?;
    let signal = signal_of(rest[..open].trim())?;
    let close = rest.find(')')?;
    let params = rest[open + 1..close].trim().to_string();
    let rest = rest[close + 1..].trim();
    let inner = rest.strip_prefix('{')?.strip_suffix('}')?;
    Some(Handler {
        signal,
        params,
        body: normalize(inner),
    })
}

/// Trims a handler body and removes the indentation its lines share, so it reads the
/// same wherever it was nested.
pub(crate) fn normalize(body: &str) -> String {
    let lines: Vec<&str> = body.trim_matches('\n').lines().collect();
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l.get(indent..).unwrap_or(l.trim_start()).trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// The connection as QML at `depth`, starting at the cursor and ending after the closing
/// brace. `target` is the target as text.
pub(crate) fn write_connection(
    connection: &Connection,
    target: &str,
    depth: usize,
    out: &mut String,
) {
    let pad = |depth: usize| INDENT.repeat(depth);
    out.push_str("Connections {\n");
    if let Some(name) = &connection.name {
        out.push_str(&format!("{}id: {name}\n", pad(depth + 1)));
    }
    out.push_str(&format!("{}target: {target}\n", pad(depth + 1)));
    for handler in &connection.handlers {
        let head = format!(
            "{}function {}({})",
            pad(depth + 1),
            handler.handler_name(),
            handler.params
        );
        let body = handler.body.trim();
        if body.is_empty() {
            out.push_str(&format!("{head} {{}}\n"));
        } else if !body.contains('\n') {
            out.push_str(&format!("{head} {{ {body} }}\n"));
        } else {
            out.push_str(&format!("{head} {{\n"));
            for line in body.lines() {
                if line.is_empty() {
                    out.push('\n');
                } else {
                    out.push_str(&format!("{}{line}\n", pad(depth + 2)));
                }
            }
            out.push_str(&format!("{}}}\n", pad(depth + 1)));
        }
    }
    out.push_str(&pad(depth));
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_lose_shared_indentation() {
        assert_eq!(
            normalize("\n        if (a) {\n            b()\n        }\n    "),
            "if (a) {\n    b()\n}"
        );
        assert_eq!(normalize(" root.x = 1 "), "root.x = 1");
    }
}
