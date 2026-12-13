//! Structural edits shared by the toolbar, the navigator and key bindings. Each one is a
//! single undoable transaction.

use gpui::{App, Entity, Point};
use scene::{catalog, Item, ItemId, Op, PropValue, Subtree};

use crate::assets::Asset;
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
    document.update(cx, |doc, cx| {
        let component = catalog::component(type_name)
            .cloned()
            .or_else(|| catalog::project_component(doc.scene(), type_name))?;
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

/// Adds 2D effect `preset` to `target` and selects the effect.
pub fn add_2d_effect(
    document: &Entity<Document>,
    target: ItemId,
    preset: &str,
    cx: &mut App,
) -> Option<ItemId> {
    document.update(cx, |doc, cx| {
        let (id, ops) = match scene::multi_effect::add_ops(doc.scene(), target, preset) {
            Ok(added) => added,
            Err(message) => {
                doc.report_error(message, cx);
                return None;
            }
        };
        doc.transact(format!("Add {preset}"), Some(vec![id]), cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        })
        .ok()
        .map(|()| id)
    })
}

/// Removes a 2D effect and shows its source again, selecting the source.
pub fn remove_2d_effect(document: &Entity<Document>, effect: ItemId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let source = match scene.item(effect).and_then(|i| i.props.get("source")) {
            Some(PropValue::ItemRef(source)) if scene.contains(*source) => Some(vec![*source]),
            _ => None,
        };
        let ops = scene::multi_effect::remove_ops(scene, effect);
        let _ = doc.transact("Remove Effect", source, cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        });
    });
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
        // State groups take their states and transitions with them.
        let mut ops = Vec::new();
        for id in &ids {
            for group in scene.subtree_ids(*id) {
                if scene
                    .item(group)
                    .is_some_and(|i| i.type_name == scene::STATE_GROUP)
                {
                    ops.extend(crate::state_commands::clear_group_ops(scene, group));
                }
            }
        }
        ops.extend(ids.iter().map(|id| Op::RemoveItem { id: *id }));
        let _ = doc.transact(label, Some(Vec::new()), cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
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

/// Adds the item an asset makes (an Image for a picture, a Text in that family for a
/// font) inside `parent`, or where `add_item` would put it, at `position` in the parent's
/// coordinates, and selects it. Returns false for assets that make no item.
pub fn add_asset_item(
    document: &Entity<Document>,
    asset: &Asset,
    parent: Option<ItemId>,
    position: Option<(f64, f64)>,
    cx: &mut App,
) -> bool {
    let Some(type_name) = asset.kind.item_type() else {
        return false;
    };
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let parent = parent
            .filter(|id| scene.contains(*id))
            .unwrap_or(scene.root());
        let index = scene.item(parent).map_or(0, |item| item.children.len());
        let stem = asset
            .file_name()
            .rsplit_once('.')
            .map_or(asset.file_name(), |(stem, _)| stem);
        let base: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let base = match base.chars().next() {
            Some(c) if c.is_ascii_alphabetic() => {
                let mut name = c.to_ascii_lowercase().to_string();
                name.push_str(&base[1..]);
                name
            }
            _ => type_name.to_ascii_lowercase(),
        };
        let (x, y) = position.unwrap_or((20., 20.));
        let mut item = Item::new(type_name, scene.unique_name(&base))
            .with_prop("x", PropValue::Number(x.round()))
            .with_prop("y", PropValue::Number(y.round()));
        match type_name {
            "Image" => {
                let (w, h) = asset.size.unwrap_or((100, 100));
                item = item
                    .with_prop("source", PropValue::Url(asset.relative.clone()))
                    .with_prop("width", PropValue::Number(f64::from(w)))
                    .with_prop("height", PropValue::Number(f64::from(h)))
                    .with_prop("fillMode", PropValue::Enum("PreserveAspectFit".into()));
            }
            _ => {
                let family = asset.family.clone().unwrap_or_else(|| stem.to_string());
                item = item
                    .with_prop("text", PropValue::String(family.clone()))
                    .with_prop("font.family", PropValue::String(family))
                    .with_prop("font.pixelSize", PropValue::Int(24))
                    .with_prop("width", PropValue::Number(200.))
                    .with_prop("height", PropValue::Number(32.));
            }
        }
        let id = item.id;
        let _ = doc.transact(
            format!("Add {}", asset.file_name()),
            Some(vec![id]),
            cx,
            |tx| {
                tx.apply(Op::InsertItem {
                    subtree: Subtree::single(item),
                    parent,
                    index,
                })
            },
        );
    });
    true
}
