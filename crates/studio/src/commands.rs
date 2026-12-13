//! Structural edits shared by the toolbar, the navigator and key bindings. Each one is a
//! single undoable transaction.

use gpui::{App, Entity, Point};
use scene::{catalog, ItemId, Op};

use crate::document::Document;

/// Adds a new item from the Components library inside the primary selection if it is a
/// container, else right after it, else in the root, and selects it. Used by the toolbar
/// and by double-clicking a component.
pub fn add_item(document: &Entity<Document>, type_name: &str, cx: &mut App) {
    let target = {
        let doc = document.read(cx);
        let scene = doc.scene();
        let primary = doc
            .selection()
            .read(cx)
            .primary()
            .filter(|id| scene.contains(*id));
        catalog::drop_target(scene, primary.unwrap_or(scene.root()))
    };
    if let Some((parent, index)) = target {
        insert_component(document, type_name, parent, index, Point::new(20., 20.), cx);
    }
}

/// Adds an item dropped from the Components library onto `target` in the navigator:
/// inside it if it is a container (or the root), else right after it.
pub fn drop_on_item(document: &Entity<Document>, type_name: &str, target: ItemId, cx: &mut App) {
    let target = catalog::drop_target(document.read(cx).scene(), target);
    if let Some((parent, index)) = target {
        insert_component(document, type_name, parent, index, Point::new(20., 20.), cx);
    }
}

/// Adds a new `type_name` item from the Components library as `parent`'s child at
/// `index`, at `position` in the parent's coordinates, and selects it. The item and any
/// import its module needs are one undo step. Returns the new item, or `None` if
/// `type_name` is not in the library or the edit failed (the error is reported).
pub fn insert_component(
    document: &Entity<Document>,
    type_name: &str,
    parent: ItemId,
    index: usize,
    position: Point<f64>,
    cx: &mut App,
) -> Option<ItemId> {
    let component = catalog::component(type_name)?;
    document.update(cx, |doc, cx| {
        let (id, ops) = component.insert_ops(doc.scene(), parent, index, position.x, position.y);
        doc.transact(
            format!("Add {}", component.label),
            Some(vec![id]),
            cx,
            |tx| ops.into_iter().try_for_each(|op| tx.apply(op)),
        )
        .ok()
        .map(|()| id)
    })
}

/// Deletes the selected items (and their children). The root cannot be deleted.
pub fn delete_selection(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let selected: Vec<ItemId> = doc.selection().read(cx).items().to_vec();
        // Skip the root and items whose ancestor is also being deleted.
        let ids: Vec<ItemId> = selected
            .iter()
            .copied()
            .filter(|id| *id != scene.root() && scene.contains(*id))
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| other != id && scene.is_ancestor_or_self(*other, *id))
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let label = match ids.as_slice() {
            [id] => format!(
                "Delete {}",
                scene.item(*id).map_or("item", |item| item.name.as_str())
            ),
            _ => format!("Delete {} items", ids.len()),
        };
        let _ = doc.transact(label, Some(Vec::new()), cx, |tx| {
            ids.iter()
                .try_for_each(|id| tx.apply(Op::RemoveItem { id: *id }))
        });
    });
}

/// Moves the primary selection one place up (`-1`) or down (`1`) among its siblings,
/// which changes its z-order and layout order.
pub fn reorder_selection(document: &Entity<Document>, delta: isize, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let Some(id) = doc.selection().read(cx).primary() else {
            return;
        };
        let (Some(parent), Some(index)) = (
            scene.item(id).and_then(|item| item.parent),
            scene.index_in_parent(id),
        ) else {
            return;
        };
        let count = scene.item(parent).map_or(0, |item| item.children.len());
        let Some(new_index) = index.checked_add_signed(delta).filter(|ix| *ix < count) else {
            return;
        };
        let label = format!(
            "Move {} {}",
            scene.item(id).map_or("", |i| i.name.as_str()),
            if delta < 0 { "up" } else { "down" }
        );
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::MoveItem {
                id,
                new_parent: parent,
                index: new_index,
            })
        });
    });
}
