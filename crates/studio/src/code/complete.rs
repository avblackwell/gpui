//! What the code editor offers to complete: types, the properties and signal handlers of
//! the object the cursor is in, item ids and their properties after a dot, keywords and
//! snippets. Built from a snapshot of the document, so it works while the text is broken.

use std::rc::Rc;

use gpui::SharedString;
use scene::SceneDocument;

use super::editor::{Completer, Completion};
use super::highlight::{self, Kind};

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// Item types and their property names.
    types: Vec<(String, Vec<String>)>,
    /// Items by id, with their type and custom property names.
    items: Vec<(String, String, Vec<String>)>,
}

const SNIPPETS: &[(&str, &str, &str)] = &[
    ("property", "property ${type} ${name}: $0", "declaration"),
    ("signal", "signal $0()", "declaration"),
    ("function", "function $0() {\n}", "declaration"),
    ("Connections", "Connections {\n    target: $0\n}", "snippet"),
    (
        "states",
        "states: [\n    State {\n        name: \"$0\"\n    }\n]",
        "snippet",
    ),
    ("import", "import $0", "keyword"),
];

const VALUE_WORDS: &[&str] = &["true", "false", "parent", "null", "undefined"];

const QT_FUNCTIONS: &[&str] = &[
    "rgba",
    "hsla",
    "hsva",
    "point",
    "size",
    "rect",
    "vector2d",
    "vector3d",
    "lighter",
    "darker",
    "tint",
    "alpha",
    "colorEqual",
    "font",
    "formatDate",
    "formatTime",
    "formatDateTime",
    "openUrlExternally",
    "resolvedUrl",
    "quit",
    "binding",
];

impl Catalog {
    pub fn new(doc: &SceneDocument) -> Self {
        let mut types: Vec<_> = doc
            .types()
            .iter()
            .map(|t| {
                let mut props: Vec<String> = t.props.iter().map(|p| p.name.to_string()).collect();
                props.sort();
                props.dedup();
                (t.name.to_string(), props)
            })
            .collect();
        types.sort();
        let mut items: Vec<_> = doc
            .items()
            .map(|item| {
                (
                    item.name.clone(),
                    item.type_name.to_string(),
                    item.custom.iter().map(|c| c.name.clone()).collect(),
                )
            })
            .collect();
        items.sort();
        Self { types, items }
    }

    fn props_of(&self, type_name: &str) -> Vec<String> {
        self.types
            .iter()
            .find(|(t, _)| t == type_name)
            .map(|(_, p)| p.clone())
            .unwrap_or_default()
    }

    /// Completions for the word ending at `cursor` in `text`.
    pub fn complete(&self, text: &str, cursor: usize) -> Vec<Completion> {
        let before = &text[..cursor];
        let word_len: usize = before
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .map(char::len_utf8)
            .sum();
        let word = &before[before.len() - word_len..];
        let lead = &before[..before.len() - word_len];
        let line = lead.rsplit('\n').next().unwrap_or("");
        let mut out = Vec::new();
        let mut push = |label: &str, insert: String, detail: SharedString| {
            out.push(Completion {
                label: label.to_string(),
                insert,
                detail,
            })
        };

        if let Some(owner) = line.strip_suffix('.') {
            // A member: `rect.wid`, `Qt.rg`.
            let owner: String = owner
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if owner == "Qt" {
                for f in QT_FUNCTIONS {
                    push(f, format!("{f}($0)"), "Qt".into());
                }
            } else if let Some((_, type_name, custom)) =
                self.items.iter().find(|(name, _, _)| *name == owner)
            {
                for p in custom {
                    push(p, p.clone(), "custom property".into());
                }
                for p in self.props_of(type_name) {
                    push(&p, p.clone(), "property".into());
                }
            } else if owner == "parent" {
                for p in self.props_of("Item") {
                    push(&p, p.clone(), "property".into());
                }
            }
        } else if line.contains(':') {
            // A value: ids, parent and literals.
            for (name, type_name, _) in &self.items {
                push(name, name.clone(), type_name.clone().into());
            }
            for w in VALUE_WORDS {
                push(w, w.to_string(), "keyword".into());
            }
            push("Qt", "Qt.".into(), "namespace".into());
        } else if line.trim().is_empty() {
            // The start of a member: properties and handlers of the enclosing object,
            // types and declarations.
            if let Some(owner) = enclosing_type(text, cursor - word_len) {
                for p in self.props_of(&owner) {
                    push(&p, format!("{p}: $0"), "property".into());
                }
                let props = self.props_of(&owner);
                for signal in scene::signals(&owner, props) {
                    let handler = scene::handler_name(&signal);
                    push(
                        &handler,
                        format!("{handler}: {{\n    $0\n}}"),
                        "signal handler".into(),
                    );
                }
                push("id", "id: $0".into(), "property".into());
            }
            for (t, _) in &self.types {
                push(t, format!("{t} {{\n    $0\n}}"), "type".into());
            }
            for (label, insert, detail) in SNIPPETS {
                push(
                    label,
                    insert.replace("${type}", "int").replace("${name}", "name"),
                    (*detail).into(),
                );
            }
        }

        // Filter by the typed word: case-sensitive prefix matches first.
        let lower = word.to_lowercase();
        let mut seen = std::collections::HashSet::new();
        out.retain(|c| seen.insert(c.label.clone()) && c.label.to_lowercase().starts_with(&lower));
        out.sort_by_key(|c| (!c.label.starts_with(word), c.label.len(), c.label.clone()));
        out.truncate(50);
        out
    }

    pub fn completer(self) -> Completer {
        let catalog = Rc::new(self);
        Rc::new(move |text: &str, cursor: usize| catalog.complete(text, cursor))
    }
}

/// The type of the object whose body contains `offset`, such as `Rectangle`.
pub fn enclosing_type(text: &str, offset: usize) -> Option<String> {
    let tokens = highlight::tokens(&text[..offset]);
    let mut depth = 0;
    for (i, t) in tokens.iter().enumerate().rev() {
        if t.kind != Kind::Punctuation {
            continue;
        }
        match &text[t.range.clone()] {
            "}" => depth += 1,
            "{" if depth == 0 => {
                let prev = tokens[..i].last()?;
                // Skip `on` handlers and groups such as `font {`, which are not types.
                return (prev.kind == Kind::Type).then(|| text[prev.range.clone()].to_string());
            }
            "{" => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(c: &Catalog, text: &str) -> Vec<String> {
        c.complete(text, text.len())
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn completes_by_place() {
        let doc = scene::sample::screen01();
        let c = Catalog::new(&doc);
        let l = labels(&c, "Rectangle {\n    wid");
        assert_eq!(l.first().map(String::as_str), Some("width"));
        let l = labels(&c, "Rectangle {\n    Rect");
        assert!(l.contains(&"Rectangle".to_string()));
        let l = labels(&c, "MouseArea {\n    onCl");
        assert!(l.contains(&"onClicked".to_string()), "{l:?}");
        let l = labels(&c, "Item {\n    x: Qt.rg");
        assert_eq!(l, vec!["rgba".to_string()]);
        assert_eq!(
            enclosing_type("Item {\n Text {\n font { }\n x", 25),
            Some("Text".into())
        );
    }
}
