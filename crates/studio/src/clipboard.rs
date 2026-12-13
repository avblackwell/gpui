//! Copy, cut, paste and duplicate for items, select all, and nudging with the arrow keys.
//!
//! Items go on the system clipboard as QML text (see [`scene::SceneDocument::items_qml`]),
//! so a copy can be pasted into another file, a code editor or Qt Design Studio, and QML
//! copied from elsewhere pastes as items.

use gpui::{App, ClipboardItem, Entity};
use scene::{ItemId, Op, PropValue, SceneDocument};

use crate::document::Document;

/// The selected items worth copying, in document order: not the root, and not an item
/// whose ancestor is also selected (it comes along with it).
pub fn copyable(scene: &SceneDocument, selected: &[ItemId]) -> Vec<ItemId> {
    let mut ids: Vec<ItemId> = selected
        .iter()
        .copied()
        .filter(|id| *id != scene.root() && scene.contains(*id))
        .filter(|id| {
            !selected
                .iter()
                .any(|other| other != id && scene.is_ancestor_or_self(*other, *id))
        })
        .collect();
    let order = scene.subtree_ids(scene.root());
    ids.sort_by_key(|id| order.iter().position(|o| o == id));
    ids.dedup();
    ids
}

/// The selection as clipboard text, or `None` when nothing copyable is selected.
pub fn selection_text(document: &Entity<Document>, cx: &App) -> Option<String> {
    let doc = document.read(cx);
    let scene = doc.scene();
    let ids = copyable(scene, doc.selection().read(cx).items());
    (!ids.is_empty()).then(|| scene.items_qml(&ids))
}

/// Copies the selected items to the clipboard. Returns whether anything was copied.
pub fn copy(document: &Entity<Document>, cx: &mut App) -> bool {
    let Some(text) = selection_text(document, cx) else {
        return false;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    true
}

/// Copies the selected items, then deletes them.
pub fn cut(document: &Entity<Document>, cx: &mut App) {
    if copy(document, cx) {
        crate::commands::delete_selection(document, cx);
    }
}

/// Pastes QML text from the clipboard as items. Returns false (and changes nothing) when
/// the clipboard holds no text that reads as items.
pub fn paste(document: &Entity<Document>, cx: &mut App) -> bool {
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return false;
    };
    paste_text(document, &text, "Paste", cx)
}

/// Copies the selected items and pastes them right after themselves, without touching the
/// clipboard.
pub fn duplicate(document: &Entity<Document>, cx: &mut App) -> bool {
    let Some(text) = selection_text(document, cx) else {
        return false;
    };
    paste_text(document, &text, "Duplicate", cx)
}

/// Inserts the items in `text` after the last selected item, in its parent, or at the
/// end of the root when nothing is selected, and selects them. One undo step.
pub fn paste_text(document: &Entity<Document>, text: &str, label: &str, cx: &mut App) -> bool {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let Ok(fragment) = scene.read_fragment(text) else {
            return false;
        };
        if fragment.subtrees.is_empty() {
            return false;
        }
        let root = scene.root();
        let selected = copyable(scene, doc.selection().read(cx).items());
        let (parent, mut index) = match selected.last() {
            Some(last) => {
                let parent = scene
                    .item(*last)
                    .and_then(|item| item.parent)
                    .unwrap_or(root);
                (parent, scene.index_in_parent(*last).map_or(0, |ix| ix + 1))
            }
            None => (root, scene.item(root).map_or(0, |item| item.children.len())),
        };
        let mut ops: Vec<Op> = fragment
            .imports
            .into_iter()
            .map(|module| Op::AddImport { module })
            .collect();
        let mut pasted = Vec::new();
        for subtree in fragment.subtrees {
            if let Some(top) = subtree.root() {
                pasted.push(top.id);
            }
            ops.push(Op::InsertItem {
                subtree,
                parent,
                index,
            });
            index += 1;
        }
        ops.extend(
            fragment
                .bindings
                .into_iter()
                .map(|(id, name, value)| Op::SetFileBinding {
                    id,
                    name,
                    value: Some(value),
                }),
        );
        let label = match pasted.len() {
            1 => label.to_string(),
            n => format!("{label} {n} items"),
        };
        doc.transact(label, Some(pasted), cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        })
        .is_ok()
    })
}

/// Selects every sibling of the selected items, or every child of the root when nothing
/// (or only the root) is selected. Hidden and locked items are left out.
pub fn select_all(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let root = scene.root();
        let parent = doc
            .selection()
            .read(cx)
            .primary()
            .filter(|id| *id != root)
            .and_then(|id| scene.item(id))
            .and_then(|item| item.parent)
            .unwrap_or(root);
        let ids: Vec<ItemId> = scene
            .item(parent)
            .map(|item| item.children.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| {
                scene
                    .item(*id)
                    .is_some_and(|item| !item.editor.hidden && !item.editor.locked)
            })
            .collect();
        doc.selection()
            .update(cx, |selection, cx| selection.set(ids, cx));
    });
}

/// Moves the selected items by `(dx, dy)` as one undo step, in the current state. Skips
/// the root, locked items, and coordinates set by a binding (such as an anchored item).
pub fn nudge(document: &Entity<Document>, dx: f64, dy: f64, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let ids = copyable(scene, doc.selection().read(cx).items());
        let mut edits = Vec::new();
        for id in ids {
            if scene.item(id).is_some_and(|item| item.editor.locked) {
                continue;
            }
            for (prop, delta) in [("x", dx), ("y", dy)] {
                if delta == 0. {
                    continue;
                }
                let current = match doc.resolve(id, prop) {
                    None => 0.,
                    Some(PropValue::Number(n)) => n,
                    Some(PropValue::Int(n)) => n as f64,
                    Some(_) => continue,
                };
                edits.push((
                    id,
                    prop.to_string(),
                    Some(PropValue::Number(current + delta)),
                ));
            }
        }
        if !edits.is_empty() {
            let _ = doc.set_props("Move", edits, cx);
        }
    });
}
