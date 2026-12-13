//! A small sample scene, shown when the editor starts without a file.

use std::sync::Arc;

use crate::{Item, Op, PropValue, Rgba, SceneDocument, State, Subtree, TypeRegistry};

fn num(n: f64) -> PropValue {
    PropValue::Number(n)
}

fn geometry(item: Item, x: f64, y: f64, w: f64, h: f64) -> Item {
    item.with_prop("x", num(x))
        .with_prop("y", num(y))
        .with_prop("width", num(w))
        .with_prop("height", num(h))
}

fn color(hex: u32) -> PropValue {
    PropValue::Color(Rgba::rgb(hex))
}

fn text(s: &str) -> PropValue {
    PropValue::String(s.into())
}

/// The "Screen01" login mock-up: a header bar, a name field, a button and a footer.
pub fn screen01() -> SceneDocument {
    let root = geometry(Item::new("Rectangle", "screen01"), 0., 0., 480., 320.)
        .with_prop("color", color(0xeaeaea));
    let mut doc = SceneDocument::with_types(Arc::new(TypeRegistry::builtin()), root);
    let root = doc.root();

    let add = |doc: &mut SceneDocument, parent, item: Item| {
        let id = item.id;
        let index = doc.item(parent).unwrap().children.len();
        doc.apply(Op::InsertItem {
            subtree: Subtree::single(item),
            parent,
            index,
        })
        .expect("sample items are valid");
        id
    };

    let header = add(
        &mut doc,
        root,
        geometry(Item::new("Rectangle", "header"), 0., 0., 480., 48.)
            .with_prop("color", color(0x41cd52)),
    );
    add(
        &mut doc,
        header,
        geometry(Item::new("Image", "logo"), 16., 12., 24., 24.)
            .with_prop("source", PropValue::Url("images/logo.png".into())),
    );
    add(
        &mut doc,
        header,
        geometry(Item::new("Text", "title"), 52., 14., 200., 20.)
            .with_prop("text", text("My Application"))
            .with_prop("color", color(0xffffff))
            .with_prop("font.pixelSize", PropValue::Int(16)),
    );
    let content = add(
        &mut doc,
        root,
        geometry(Item::new("Column", "content"), 120., 110., 240., 80.)
            .with_prop("spacing", num(16.)),
    );
    add(
        &mut doc,
        content,
        geometry(Item::new("TextField", "nameField"), 0., 0., 240., 32.)
            .with_prop("placeholderText", text("Enter your name")),
    );
    let button = add(
        &mut doc,
        content,
        geometry(Item::new("Button", "submitButton"), 60., 48., 120., 32.)
            .with_prop("text", text("Submit")),
    );
    add(
        &mut doc,
        root,
        geometry(Item::new("Text", "footer"), 200., 294., 80., 16.)
            .with_prop("text", text("footer"))
            .with_prop(
                "horizontalAlignment",
                PropValue::Enum("AlignHCenter".into()),
            )
            .with_prop("color", color(0x707070))
            .with_prop("font.pixelSize", PropValue::Int(12)),
    );

    let mut pressed = State::new("pressed");
    pressed
        .overrides
        .insert((button, "opacity".into()), num(0.7));
    doc.apply(Op::AddState {
        state: pressed,
        index: 0,
    })
    .expect("sample state is valid");

    doc
}
