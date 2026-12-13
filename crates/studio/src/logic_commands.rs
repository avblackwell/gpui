//! Edits made in the Connections view: signal connections, bindings and custom
//! properties. Each is one undoable transaction.

use gpui::{App, Entity};
use scene::{
    signals, Action, Connection, ConnectionId, ConnectionTarget, CustomProperty, Expr, Handler,
    ItemId, Op, PropValue, SceneDocument, Statement,
};

use crate::document::Document;

/// The signals `id` offers: its type's own, then change signals of its properties and
/// custom properties.
pub fn item_signals(doc: &SceneDocument, id: ItemId) -> Vec<String> {
    let Some(item) = doc.item(id) else {
        return Vec::new();
    };
    let mut props: Vec<String> = doc
        .types()
        .get(&item.type_name)
        .map(|info| info.props.iter().map(|p| p.name.to_string()).collect())
        .unwrap_or_default();
    props.extend(
        scene::logic_helper::outputs(&item.type_name)
            .iter()
            .map(|p| p.to_string()),
    );
    props.extend(item.custom.iter().map(|p| p.name.clone()));
    signals(&item.type_name, props)
}

/// The properties of `id` a binding or action can name: its type's, then its custom ones.
pub fn item_properties(doc: &SceneDocument, id: ItemId) -> Vec<String> {
    let Some(item) = doc.item(id) else {
        return Vec::new();
    };
    let mut props: Vec<String> = doc
        .types()
        .get(&item.type_name)
        .map(|info| info.props.iter().map(|p| p.name.to_string()).collect())
        .unwrap_or_default();
    props.extend(
        scene::logic_helper::outputs(&item.type_name)
            .iter()
            .map(|p| p.to_string()),
    );
    props.extend(item.custom.iter().map(|p| p.name.clone()));
    props
}

/// Adds a connection on `target`'s first signal, inside `target`, and returns where it is.
pub fn add_connection(
    document: &Entity<Document>,
    target: ItemId,
    cx: &mut App,
) -> Option<(ItemId, ConnectionId)> {
    document.update(cx, |doc, cx| {
        let scene = doc.scene();
        let item = scene.item(target)?;
        let signal = item_signals(scene, target).into_iter().next()?;
        let mut connections = item.connections.clone();
        let id = ConnectionId::new();
        connections.push(Connection {
            id,
            name: None,
            target: ConnectionTarget::Item(target),
            handlers: vec![Handler::new(
                signal.clone(),
                Action::PrintMessage {
                    message: format!("{} {signal}", item.name),
                }
                .to_js(),
            )],
        });
        doc.transact("Add connection", None, cx, |tx| {
            tx.apply(Op::SetConnections {
                id: target,
                connections,
            })
        })
        .ok()?;
        Some((target, id))
    })
}

/// Changes one connection of `owner` with `edit`, as one undo step labelled `label`.
pub fn edit_connection(
    document: &Entity<Document>,
    owner: ItemId,
    id: ConnectionId,
    label: &str,
    edit: impl FnOnce(&mut Connection, &SceneDocument),
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let Some(item) = doc.scene().item(owner) else {
            return;
        };
        let mut connections = item.connections.clone();
        let Some(connection) = connections.iter_mut().find(|c| c.id == id) else {
            return;
        };
        edit(connection, doc.scene());
        if connections == item.connections {
            return;
        }
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::SetConnections {
                id: owner,
                connections,
            })
        });
    });
}

/// Removes one handler of a connection, and the connection once it has none left.
pub fn remove_handler(
    document: &Entity<Document>,
    owner: ItemId,
    id: ConnectionId,
    handler: usize,
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let Some(item) = doc.scene().item(owner) else {
            return;
        };
        let mut connections = item.connections.clone();
        if let Some(connection) = connections.iter_mut().find(|c| c.id == id) {
            if handler < connection.handlers.len() {
                connection.handlers.remove(handler);
            }
        }
        connections.retain(|c| !c.handlers.is_empty());
        let _ = doc.transact("Remove connection", None, cx, |tx| {
            tx.apply(Op::SetConnections {
                id: owner,
                connections,
            })
        });
    });
}

/// Rewrites a handler's statement, keeping the rest of the connection.
pub fn edit_statement(
    document: &Entity<Document>,
    owner: ItemId,
    id: ConnectionId,
    handler: usize,
    edit: impl FnOnce(&mut Statement),
    cx: &mut App,
) {
    edit_connection(
        document,
        owner,
        id,
        "Edit connection",
        |connection, _| {
            let Some(h) = connection.handlers.get_mut(handler) else {
                return;
            };
            let Some(mut statement) = Statement::parse(&h.body) else {
                return;
            };
            edit(&mut statement);
            h.body = statement.to_js();
        },
        cx,
    );
}

/// Replaces an item's custom properties.
pub fn set_custom_properties(
    document: &Entity<Document>,
    id: ItemId,
    label: &str,
    edit: impl FnOnce(&mut Vec<CustomProperty>),
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let Some(item) = doc.scene().item(id) else {
            return;
        };
        let mut properties = item.custom.clone();
        edit(&mut properties);
        if properties == item.custom {
            return;
        }
        let _ = doc.transact(label, None, cx, |tx| {
            tx.apply(Op::SetCustomProperties { id, properties })
        });
    });
}

/// A name like `property1` that `id` does not use yet.
pub fn new_property_name(doc: &SceneDocument, id: ItemId) -> String {
    let used = item_properties(doc, id);
    (1..)
        .map(|n| format!("property{n}"))
        .find(|name| !used.contains(name))
        .expect("a free name")
}

/// Binds `prop` of `id` to `expression` in the current editing context, or removes the
/// binding when `expression` is empty. A custom property gets the expression as its value.
pub fn set_binding(
    document: &Entity<Document>,
    id: ItemId,
    prop: &str,
    expression: &str,
    cx: &mut App,
) {
    let custom = document
        .read(cx)
        .scene()
        .custom_property(id, prop)
        .is_some();
    if custom {
        let prop = prop.to_string();
        let expression = expression.trim().to_string();
        set_custom_properties(
            document,
            id,
            "Edit binding",
            move |props| {
                if let Some(p) = props.iter_mut().find(|p| p.name == prop) {
                    p.value = (!expression.is_empty()).then(|| Expr::new(expression));
                }
            },
            cx,
        );
        return;
    }
    let value = (!expression.trim().is_empty())
        .then(|| PropValue::Binding(Expr::new(expression.trim().to_string())));
    document.update(cx, |doc, cx| {
        let _ = doc.set_prop(id, prop, value, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Selection;
    use gpui::{AppContext, TestAppContext};
    use scene::sample;

    #[gpui::test]
    fn connections_and_properties_edit_and_undo(cx: &mut TestAppContext) {
        let document = cx.update(|cx| {
            let selection = cx.new(|_| Selection::default());
            cx.new(|_| Document::new(sample::screen01(), selection))
        });
        let root = document.read_with(cx, |doc, _| doc.scene().root());

        let (owner, id) = cx.update(|cx| add_connection(&document, root, cx)).unwrap();
        document.read_with(cx, |doc, _| {
            let c = &doc.scene().item(owner).unwrap().connections[0];
            assert_eq!(c.id, id);
            assert_eq!(c.handlers[0].signal, "xChanged");
            assert!(c.handlers[0].body.starts_with("console.log("));
        });
        cx.update(|cx| {
            edit_statement(
                &document,
                owner,
                id,
                0,
                |s| {
                    s.action = Action::ChangeState {
                        target: "root".into(),
                        state: "big".into(),
                    }
                },
                cx,
            )
        });
        document.read_with(cx, |doc, _| {
            let c = &doc.scene().item(owner).unwrap().connections[0];
            assert_eq!(c.handlers[0].body, "root.state = \"big\"");
        });

        cx.update(|cx| {
            set_custom_properties(
                &document,
                root,
                "Add property",
                |props| props.push(CustomProperty::new("speed", "real", Some("2"))),
                cx,
            );
            set_binding(&document, root, "speed", "width / 100", cx);
        });
        document.read_with(cx, |doc, _| {
            let p = doc.scene().custom_property(root, "speed").unwrap();
            assert_eq!(p.value.as_ref().unwrap().source, "width / 100");
            assert_eq!(new_property_name(doc.scene(), root), "property1");
            assert!(item_signals(doc.scene(), root).contains(&"speedChanged".to_string()));
        });

        cx.update(|cx| remove_handler(&document, owner, id, 0, cx));
        document.read_with(cx, |doc, _| assert!(doc.scene().connections().is_empty()));
        // Undo the removal, the binding, the property, the edit.
        for _ in 0..4 {
            document.update(cx, |doc, cx| doc.undo(cx));
        }
        document.read_with(cx, |doc, _| {
            assert!(doc.scene().custom_property(root, "speed").is_none());
            let c = &doc.scene().item(owner).unwrap().connections[0];
            assert!(c.handlers[0].body.starts_with("console.log("));
        });
    }
}
