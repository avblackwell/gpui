//! Items copied out of one document and pasted into another (or the same) one.
//!
//! [`SceneDocument::items_qml`] writes items as QML text, the form they take on the
//! clipboard, so they can also be pasted into a code editor or Qt Design Studio.
//! [`SceneDocument::read_fragment`] reads such text back as subtrees ready to insert,
//! renamed so that no QML id clashes with one already in the document.

use std::collections::{HashMap, HashSet};

use crate::op::Subtree;
use crate::{ItemId, LoadError, PropValue, SceneDocument};

/// The comment that marks a plain `Item` as a wrapper around several copied items rather
/// than an item of its own.
pub const SEVERAL_ITEMS: &str = "// Qt Design Studio clipboard: several items";

/// Items read from QML text, ready to insert.
#[derive(Debug)]
pub struct Fragment {
    /// One subtree for each top-level item, in order.
    pub subtrees: Vec<Subtree>,
    /// Modules the text imports that the document does not.
    pub imports: Vec<String>,
    /// Bindings the model keeps as text, such as anchors, by item: apply them with
    /// [`crate::Op::SetFileBinding`] once the subtrees are in.
    pub bindings: Vec<(ItemId, String, String)>,
}

impl SceneDocument {
    /// Items as the text of a QML file, with this file's imports: one item as itself,
    /// several inside a plain `Item` marked with [`SEVERAL_ITEMS`].
    pub fn items_qml(&self, ids: &[ItemId]) -> String {
        match ids {
            [id] => self.item_qml(*id),
            _ => super::write::write_items(self, ids),
        }
    }

    /// Reads `text`, as [`items_qml`](Self::items_qml) writes it, into subtrees that can be
    /// inserted into this document. Ids that this document already uses are renamed, with
    /// every reference to them in the text; items without an id get a generated one that
    /// is free here.
    pub fn read_fragment(&self, text: &str) -> Result<Fragment, LoadError> {
        let declared = declared_ids(text);
        let mut renames = HashMap::new();
        let mut taken: HashSet<String> = declared.iter().cloned().collect();
        for name in &declared {
            if self.name_in_use(name) {
                let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
                let base = if base.is_empty() { "item" } else { base };
                let mut n = 1;
                let fresh = loop {
                    let candidate = format!("{base}{n}");
                    if !self.name_in_use(&candidate) && !taken.contains(&candidate) {
                        break candidate;
                    }
                    n += 1;
                };
                taken.insert(fresh.clone());
                renames.insert(name.clone(), fresh);
            }
        }
        let text = rename_identifiers(text, &renames);
        let reserved = |name: &str| self.name_in_use(name);
        let loaded = super::read::read_reserving(&text, self.types_arc(), &reserved)?;
        let parsed = loaded.document;
        let root = parsed.root();
        let several = text.lines().any(|line| line.trim() == SEVERAL_ITEMS);
        let tops: Vec<ItemId> = if several {
            parsed
                .item(root)
                .map_or(Vec::new(), |item| item.children.clone())
        } else {
            vec![root]
        };
        let subtrees: Vec<Subtree> = tops
            .iter()
            .map(|top| {
                let ids = parsed.subtree_ids(*top);
                let inside: HashSet<ItemId> = ids.iter().copied().collect();
                let items = ids
                    .iter()
                    .filter_map(|id| parsed.item(*id).cloned())
                    .map(|mut item| {
                        if item.id == *top {
                            item.parent = None;
                        }
                        // References to items left behind (such as the wrapper) are dropped.
                        item.props.retain(|_, value| match value {
                            PropValue::ItemRef(target) => inside.contains(target),
                            _ => true,
                        });
                        item
                    })
                    .collect();
                Subtree {
                    items,
                    overrides: Vec::new(),
                }
            })
            .collect();
        let bindings = subtrees
            .iter()
            .flat_map(|subtree| subtree.items.iter().map(|item| item.id))
            .flat_map(|id| {
                parsed
                    .file_bindings(id)
                    .into_iter()
                    .map(move |(name, value)| (id, name, value))
            })
            .collect();
        let imports = super::header_imports(parsed.qml.header.as_deref().unwrap_or(""))
            .filter(|module| !self.has_import(module))
            .map(str::to_string)
            .collect();
        Ok(Fragment {
            subtrees,
            imports,
            bindings,
        })
    }
}

/// The names declared with `id: name` in `text`, in order.
fn declared_ids(text: &str) -> Vec<String> {
    let tokens = tokens(text);
    let mut out = Vec::new();
    for window in tokens.windows(3) {
        if let [Token::Ident(_, "id"), Token::Punct(':'), Token::Ident(_, name)] = window {
            if !out.iter().any(|n| n == name) {
                out.push((*name).to_string());
            }
        }
    }
    out
}

/// `text` with every identifier in `renames` replaced, except where it follows a `.`
/// (a property of something else) or is a property name before a `:`.
fn rename_identifiers(text: &str, renames: &HashMap<String, String>) -> String {
    if renames.is_empty() {
        return text.to_string();
    }
    let tokens = tokens(text);
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (index, token) in tokens.iter().enumerate() {
        let Token::Ident(at, name) = token else {
            continue;
        };
        let Some(new) = renames.get(*name) else {
            continue;
        };
        let after_dot = index > 0 && matches!(tokens[index - 1], Token::Punct('.'));
        let is_key = matches!(tokens.get(index + 1), Some(Token::Punct(':')))
            && !matches!(
                index.checked_sub(1).map(|i| &tokens[i]),
                Some(Token::Punct('?'))
            );
        let is_id_value = index >= 2
            && matches!(tokens[index - 2], Token::Ident(_, "id"))
            && matches!(tokens[index - 1], Token::Punct(':'));
        if after_dot || (is_key && !is_id_value) {
            continue;
        }
        out.push_str(&text[copied..*at]);
        out.push_str(new);
        copied = at + name.len();
    }
    out.push_str(&text[copied..]);
    out
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    /// An identifier and its byte offset.
    Ident(usize, &'a str),
    Punct(char),
}

/// Identifiers and punctuation, skipping strings, comments, numbers and whitespace.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b'"' | b'\'' | b'`' => {
                i += 1;
                while i < bytes.len() && bytes[i] != c {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            _ if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
                {
                    i += 1;
                }
                out.push(Token::Ident(start, &text[start..i]));
            }
            _ if c.is_ascii_digit() => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                    i += 1;
                }
            }
            _ if c.is_ascii_whitespace() => i += 1,
            _ if c.is_ascii() => {
                out.push(Token::Punct(c as char));
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_skips_properties_strings_and_keys() {
        let renames = HashMap::from([("box".to_string(), "box1".to_string())]);
        let text = "Rectangle { id: box; width: box.height; property string s: \"box\"; Text { text: other.box } }";
        assert_eq!(
            rename_identifiers(text, &renames),
            "Rectangle { id: box1; width: box1.height; property string s: \"box\"; Text { text: other.box } }"
        );
        assert_eq!(declared_ids(text), vec!["box".to_string()]);
    }
}
