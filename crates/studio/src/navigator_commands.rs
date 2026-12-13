//! Navigator edits: reparenting, arranging, locking, hiding in the editor, isolating and
//! exporting items as property aliases. Each is one undoable step.

use gpui::{App, Entity};
use scene::{CustomProperty, EditorFlags, ItemId, Op, SceneDocument};

use crate::document::Document;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Locked,
    Hidden,
}

/// Turns a flag on or off for `id`.
pub fn toggle_flag(document: &Entity<Document>, id: ItemId, flag: Flag, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let Some(item) = doc.scene().item(id) else {
            return;
        };
        let mut flags: EditorFlags = item.editor;
        let (on, verb) = match flag {
            Flag::Locked => {
                flags.locked = !flags.locked;
                (flags.locked, ["Unlock", "Lock"])
            }
            Flag::Hidden => {
                flags.hidden = !flags.hidden;
                (flags.hidden, ["Show", "Hide"])
            }
        };
        let label = format!("{} {}", verb[on as usize], item.name);
        // A locked item cannot stay selected for canvas edits.
        let select = (flag == Flag::Locked && on).then(Vec::new);
        let _ = doc.transact(label, select, cx, |tx| {
            tx.apply(Op::SetEditorFlags { id, flags })
        });
    });
}

/// The selected items that can move, top-level only (no item whose parent is selected
/// too), in tree order.
fn movable(doc: &Document, cx: &App) -> Vec<ItemId> {
    let scene = doc.scene();
    let selected = doc.selection().read(cx).items().to_vec();
    scene
        .flatten()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| selected.contains(id) && *id != scene.root())
        .filter(|id| {
            !selected
                .iter()
                .any(|other| other != id && scene.is_ancestor_or_self(*other, *id))
        })
        .collect()
}

/// Moves the selection out of its parent, to just after it (the left arrow).
pub fn move_out(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let ids = movable(doc, cx);
        let selection = doc.selection().read(cx).items().to_vec();
        let _ = doc.transact("Move out of parent", Some(selection), cx, |tx| {
            for id in ids.into_iter().rev() {
                let scene = tx.doc();
                let Some(parent) = scene.item(id).and_then(|i| i.parent) else {
                    continue;
                };
                let Some(grand) = scene.item(parent).and_then(|p| p.parent) else {
                    continue;
                };
                let index = scene.index_in_parent(parent).unwrap_or(0) + 1;
                tx.apply(Op::MoveItem {
                    id,
                    new_parent: grand,
                    index,
                })?;
            }
            Ok(())
        });
    });
}

/// Moves the selection into the sibling above it, as its last children (the right arrow).
pub fn move_in(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let ids = movable(doc, cx);
        let selection = doc.selection().read(cx).items().to_vec();
        let _ = doc.transact("Move into item above", Some(selection), cx, |tx| {
            for id in ids {
                let scene = tx.doc();
                let Some(parent) = scene.item(id).and_then(|i| i.parent) else {
                    continue;
                };
                let index = scene.index_in_parent(id).unwrap_or(0);
                let Some(above) = index
                    .checked_sub(1)
                    .and_then(|i| scene.item(parent)?.children.get(i).copied())
                else {
                    continue;
                };
                let end = scene.item(above).map_or(0, |a| a.children.len());
                tx.apply(Op::MoveItem {
                    id,
                    new_parent: above,
                    index: end,
                })?;
            }
            Ok(())
        });
    });
}

/// Whether `ids` can be dropped into `target`: not into themselves or their children.
pub fn can_move_into(scene: &SceneDocument, ids: &[ItemId], target: ItemId) -> bool {
    !ids.is_empty()
        && ids
            .iter()
            .all(|id| *id != scene.root() && !scene.is_ancestor_or_self(*id, target))
}

/// Makes `ids` the last children of `target`, as when rows are dropped on it.
pub fn move_into(document: &Entity<Document>, ids: Vec<ItemId>, target: ItemId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        if !can_move_into(doc.scene(), &ids, target) {
            return;
        }
        let name = doc
            .scene()
            .item(target)
            .map_or(String::new(), |t| t.name.clone());
        let _ = doc.transact(format!("Move into {name}"), Some(ids.clone()), cx, |tx| {
            for id in &ids {
                let scene = tx.doc();
                let mut index = scene.item(target).map_or(0, |t| t.children.len());
                if scene.item(*id).and_then(|i| i.parent) == Some(target) {
                    index -= 1;
                }
                tx.apply(Op::MoveItem {
                    id: *id,
                    new_parent: target,
                    index,
                })?;
            }
            Ok(())
        });
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    BringToFront,
    SendToBack,
    BringForward,
    SendBackward,
    /// Reverses the order of the selected siblings.
    Reverse,
}

impl Arrange {
    pub const ALL: [Arrange; 5] = [
        Arrange::BringToFront,
        Arrange::BringForward,
        Arrange::SendBackward,
        Arrange::SendToBack,
        Arrange::Reverse,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Arrange::BringToFront => "Bring to Front",
            Arrange::SendToBack => "Send to Back",
            Arrange::BringForward => "Bring Forward",
            Arrange::SendBackward => "Send Backward",
            Arrange::Reverse => "Reverse",
        }
    }
}

/// The selected items' new order among their siblings. `children` is the parent's
/// child list and `selected` the selected ones among them.
pub fn arranged(children: &[ItemId], selected: &[ItemId], how: Arrange) -> Vec<ItemId> {
    let is_sel = |id: &ItemId| selected.contains(id);
    let mut out = children.to_vec();
    match how {
        Arrange::BringToFront => {
            out.retain(|id| !is_sel(id));
            out.extend(children.iter().filter(|id| is_sel(id)));
        }
        Arrange::SendToBack => {
            out.retain(|id| !is_sel(id));
            let front: Vec<_> = children.iter().filter(|id| is_sel(id)).copied().collect();
            out.splice(0..0, front);
        }
        Arrange::BringForward => {
            for i in (0..out.len().saturating_sub(1)).rev() {
                if is_sel(&out[i]) && !is_sel(&out[i + 1]) {
                    out.swap(i, i + 1);
                }
            }
        }
        Arrange::SendBackward => {
            for i in 1..out.len() {
                if is_sel(&out[i]) && !is_sel(&out[i - 1]) {
                    out.swap(i, i - 1);
                }
            }
        }
        Arrange::Reverse => {
            let positions: Vec<usize> = (0..out.len()).filter(|i| is_sel(&out[*i])).collect();
            let items: Vec<ItemId> = positions.iter().map(|i| out[*i]).collect();
            for (p, id) in positions.iter().zip(items.into_iter().rev()) {
                out[*p] = id;
            }
        }
    }
    out
}

pub fn arrange(document: &Entity<Document>, how: Arrange, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let ids = movable(doc, cx);
        let mut parents: Vec<ItemId> = ids
            .iter()
            .filter_map(|id| doc.scene().item(*id)?.parent)
            .collect();
        parents.dedup();
        let selection = doc.selection().read(cx).items().to_vec();
        let _ = doc.transact(how.label(), Some(selection), cx, |tx| {
            for parent in parents {
                let children = tx
                    .doc()
                    .item(parent)
                    .map_or(Vec::new(), |p| p.children.clone());
                let order = arranged(&children, &ids, how);
                for (index, id) in order.into_iter().enumerate() {
                    if tx.doc().index_in_parent(id) != Some(index) {
                        tx.apply(Op::MoveItem {
                            id,
                            new_parent: parent,
                            index,
                        })?;
                    }
                }
            }
            Ok(())
        });
    });
}

/// The root's `property alias` that exports `id`, if any.
pub fn alias_of(scene: &SceneDocument, id: ItemId) -> Option<String> {
    let name = &scene.item(id)?.name;
    scene
        .item(scene.root())?
        .custom
        .iter()
        .find(|p| {
            p.type_name == "alias" && p.value.as_ref().is_some_and(|v| v.source.trim() == name)
        })
        .map(|p| p.name.clone())
}

/// Exports `id` as a property alias of the component (`property alias button: button`
/// on the root), or removes the export.
pub fn toggle_alias(document: &Entity<Document>, id: ItemId, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let root = scene.root();
        if id == root {
            return;
        }
        let Some(name) = scene.item(id).map(|i| i.name.clone()) else {
            return;
        };
        let mut props = scene.item(root).map_or(Vec::new(), |r| r.custom.clone());
        let label = if let Some(alias) = alias_of(scene, id) {
            props.retain(|p| p.name != alias);
            format!("Stop exporting {name}")
        } else {
            let mut alias = name.clone();
            let taken = |n: &str| props.iter().any(|p| p.name == n);
            if taken(&alias) {
                alias = format!("{name}Alias");
            }
            props.push(CustomProperty::new(alias, "alias", Some(&name)));
            format!("Export {name}")
        };
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::SetCustomProperties {
                id: root,
                properties: props,
            })
        });
    });
}

/// Isolate Selection: only the selected items show on the canvas.
pub fn isolate_selection(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| {
        let selected = doc.selection().read(cx).items().to_vec();
        doc.set_isolated(Some(selected), cx);
    });
}

pub fn show_all(document: &Entity<Document>, cx: &mut App) {
    document.update(cx, |doc, cx| doc.set_isolated(None, cx));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Selection;
    use gpui::{AppContext, TestAppContext};

    fn ids(n: usize) -> Vec<ItemId> {
        (0..n).map(|_| ItemId::new()).collect()
    }

    #[test]
    fn arranging_orders() {
        let c = ids(4);
        let sel = vec![c[1]];
        assert_eq!(
            arranged(&c, &sel, Arrange::BringToFront),
            vec![c[0], c[2], c[3], c[1]]
        );
        assert_eq!(
            arranged(&c, &sel, Arrange::SendToBack),
            vec![c[1], c[0], c[2], c[3]]
        );
        assert_eq!(
            arranged(&c, &sel, Arrange::BringForward),
            vec![c[0], c[2], c[1], c[3]]
        );
        assert_eq!(
            arranged(&c, &sel, Arrange::SendBackward),
            vec![c[1], c[0], c[2], c[3]]
        );
        let sel = vec![c[0], c[2], c[3]];
        assert_eq!(
            arranged(&c, &sel, Arrange::Reverse),
            vec![c[3], c[1], c[2], c[0]]
        );
        // Already at the front stays put.
        assert_eq!(arranged(&c, &[c[3]], Arrange::BringForward), c);
    }

    #[gpui::test]
    fn reparent_lock_hide_and_export(cx: &mut TestAppContext) {
        let doc = cx.new(|cx| {
            let selection = cx.new(|_| Selection::default());
            let qml = "import QtQuick\nItem {\n    id: root\n    Rectangle { id: a }\n    Rectangle { id: b }\n}\n";
            Document::new(scene::SceneDocument::from_qml(qml).unwrap().document, selection)
        });
        cx.update(|cx| {
            let find = |name: &str, cx: &App| doc.read(cx).scene().find_by_name(name).unwrap().id;
            let (a, b, root) = (find("a", cx), find("b", cx), find("root", cx));
            let selection = doc.read(cx).selection().clone();
            selection.update(cx, |s, cx| s.set(vec![b], cx));
            move_in(&doc, cx);
            assert_eq!(doc.read(cx).scene().item(b).unwrap().parent, Some(a));
            move_out(&doc, cx);
            assert_eq!(
                doc.read(cx).scene().item(root).unwrap().children,
                vec![a, b]
            );
            move_into(&doc, vec![a], b, cx);
            assert_eq!(doc.read(cx).scene().item(a).unwrap().parent, Some(b));
            assert!(
                !can_move_into(doc.read(cx).scene(), &[b], a),
                "not into its own child"
            );

            toggle_flag(&doc, b, Flag::Locked, cx);
            assert!(
                doc.read(cx).is_locked(a),
                "children of a locked item are locked"
            );
            toggle_flag(&doc, b, Flag::Hidden, cx);
            let (hidden, _) = doc.read(cx).canvas_filter();
            assert!(hidden.contains(&a) && hidden.contains(&b));
            let qml = doc.read(cx).scene().to_qml();
            assert!(qml.contains("D{i:1;invisible:true;locked:true}"), "{qml}");
            let reread = scene::SceneDocument::from_qml(&qml).unwrap().document;
            assert_eq!(
                reread.find_by_name("b").unwrap().editor,
                EditorFlags {
                    locked: true,
                    hidden: true
                }
            );

            toggle_alias(&doc, a, cx);
            assert_eq!(alias_of(doc.read(cx).scene(), a), Some("a".into()));
            assert!(doc
                .read(cx)
                .scene()
                .to_qml()
                .contains("property alias a: a"));
            toggle_alias(&doc, a, cx);
            assert_eq!(alias_of(doc.read(cx).scene(), a), None);

            toggle_flag(&doc, b, Flag::Hidden, cx);
            selection.update(cx, |s, cx| s.set(vec![a], cx));
            isolate_selection(&doc, cx);
            let (hidden, bare) = doc.read(cx).canvas_filter();
            assert!(bare.contains(&root) && !hidden.contains(&a));
            show_all(&doc, cx);
            assert!(doc.read(cx).isolated().is_none());
        });
    }
}
