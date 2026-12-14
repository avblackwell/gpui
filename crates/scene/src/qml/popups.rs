//! Popups for running: in the editor a `Popup`, `Dialog`, `Menu` or `Drawer` inside an
//! item is kept as code, since it is hidden until opened. A running design needs them as
//! items, so [`SceneDocument::with_popups`] reads each one and adds it under the item it
//! is in, hidden.

use std::collections::HashSet;
use std::sync::Arc;

use super::{read, Entry};
use crate::{ItemId, PropValue, SceneDocument};

/// The type an object's text starts with, if it is a popup: `Dialog { ... }`.
fn popup_type(text: &str) -> Option<&str> {
    let head = text.trim_start();
    let name: &str = head
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .next()?;
    let rest = head[name.len()..].trim_start();
    (rest.starts_with('{') && crate::controls::is_popup(name)).then_some(name)
}

/// Where a Drawer sits when open, unless it says: along its `edge` of its parent (the
/// left one unless it names another), as long as that edge.
fn drawer_geometry(popup: &SceneDocument, id: ItemId, item: &mut crate::Item) {
    let edge = popup
        .file_binding(id, "edge")
        .map(|e| e.source.clone())
        .unwrap_or_default();
    let declared = |item: &crate::Item, name: &str| {
        item.props.contains_key(name) || popup.file_binding(id, name).is_some()
    };
    let (x, y, w, h) = if edge.ends_with("RightEdge") {
        ("parent.width - width", "0", None, Some("parent.height"))
    } else if edge.ends_with("TopEdge") {
        ("0", "0", Some("parent.width"), None)
    } else if edge.ends_with("BottomEdge") {
        ("0", "parent.height - height", Some("parent.width"), None)
    } else {
        ("0", "0", None, Some("parent.height"))
    };
    for (name, source) in [("x", Some(x)), ("y", Some(y)), ("width", w), ("height", h)] {
        if let Some(source) = source.filter(|_| !declared(item, name)) {
            item.props
                .insert(name.into(), PropValue::Binding(crate::Expr::new(source)));
        }
    }
}

impl SceneDocument {
    /// Whether any item holds a popup kept as code.
    pub fn has_popups(&self) -> bool {
        self.qml.items.values().any(|layout| {
            layout
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Text { text, .. } if popup_type(text).is_some()))
        })
    }

    /// A copy in which every popup kept as code is an item, the last child of the item it
    /// was in, with `visible: false` unless it says otherwise. Items keep their ids. For
    /// running only: the copy is not meant to be saved.
    pub fn with_popups(&self) -> SceneDocument {
        let mut out = self.clone();
        if !self.has_popups() {
            return out;
        }
        let header = self.qml.header.clone().unwrap_or_default();
        let mut taken: HashSet<String> = self.items.values().map(|i| i.name.clone()).collect();
        let parents: Vec<ItemId> = self.items.keys().copied().collect();
        let qml = Arc::make_mut(&mut out.qml);
        for parent in parents {
            let Some(layout) = qml.items.get_mut(&parent) else {
                continue;
            };
            let mut popups = Vec::new();
            layout.entries.retain(|entry| match entry {
                Entry::Text { text, .. } if popup_type(text).is_some() => {
                    popups.push(text.clone());
                    false
                }
                _ => true,
            });
            for text in popups {
                let source = format!("{header}\n{text}\n");
                let reserved = |name: &str| taken.contains(name) || self.name_in_use(name);
                let Ok(loaded) = read::read_reserving(&source, self.types.clone(), &reserved)
                else {
                    continue;
                };
                let popup = loaded.document;
                let top = popup.root();
                for id in popup.subtree_ids(top) {
                    let Some(mut item) = popup.item(id).cloned() else {
                        continue;
                    };
                    if id == top {
                        item.parent = Some(parent);
                        let declared = item.props.contains_key("visible")
                            || popup.file_binding(id, "visible").is_some();
                        if !declared {
                            item.props.insert("visible".into(), PropValue::Bool(false));
                        }
                        if item.type_name.rsplit('.').next() == Some("Drawer") {
                            drawer_geometry(&popup, id, &mut item);
                        }
                    }
                    taken.insert(item.name.clone());
                    out.items.insert(id, item);
                    if let Some(layout) = popup.qml.items.get(&id) {
                        qml.items.insert(id, layout.clone());
                    }
                }
                if let Some(holder) = out.items.get_mut(&parent) {
                    holder.children.push(top);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_become_hidden_items_for_running() {
        let text = r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 300
    height: 200

    Button {
        text: "Open"
        onClicked: dialog.open()
    }

    Dialog {
        id: dialog
        title: "Hello"
        Button {
            id: ok
            onClicked: dialog.close()
        }
    }
}
"#;
        let doc = SceneDocument::from_qml(text).unwrap().document;
        assert!(doc.find_by_name("dialog").is_none(), "kept as code");
        assert!(doc.has_popups());
        let running = doc.with_popups();
        let dialog = running.find_by_name("dialog").unwrap().id;
        let ok = running.find_by_name("ok").unwrap().id;
        assert_eq!(running.item(dialog).unwrap().parent, Some(running.root()));
        assert_eq!(running.item(ok).unwrap().parent, Some(dialog));
        assert_eq!(
            running.item(dialog).unwrap().props.get("visible"),
            Some(&PropValue::Bool(false))
        );
        // The button keeps its id and its handler.
        let button = doc.item(doc.root()).unwrap().children[0];
        assert!(running.item(button).is_some());
        assert_eq!(running.item_script(ok).handlers.len(), 1);
        assert_eq!(running.item_script(running.root()).handlers.len(), 0);
    }
}
