//! 2D effects: Qt Quick's `MultiEffect`, which draws a source item blurred, with a shadow
//! or glow, colorized or masked. An effect is added next to its source with
//! `source: item` and `anchors.fill: item`, and the source is hidden so only the effect
//! shows, as Qt documents it.

use crate::types::PropSpec;
use crate::value::{PropKind as K, PropValue as V, Rgba};
use crate::{Item, ItemId, Op, PropValue, SceneDocument, Subtree};

pub const MULTI_EFFECT: &str = "MultiEffect";
pub const EFFECTS_MODULE: &str = "QtQuick.Effects";

/// The effects offered to add, with the values each starts with.
pub fn presets() -> Vec<(&'static str, Vec<(&'static str, PropValue)>)> {
    let on = |name| (name, V::Bool(true));
    let num = |name, n: f64| (name, V::Number(n));
    vec![
        (
            "Blur",
            vec![on("blurEnabled"), num("blur", 0.6), num("blurMax", 32.)],
        ),
        (
            "Drop Shadow",
            vec![
                on("shadowEnabled"),
                num("shadowBlur", 0.5),
                num("shadowHorizontalOffset", 4.),
                num("shadowVerticalOffset", 4.),
                ("shadowColor", V::Color(Rgba::rgb(0x000000))),
            ],
        ),
        (
            "Glow",
            vec![
                on("shadowEnabled"),
                num("shadowBlur", 1.),
                num("shadowHorizontalOffset", 0.),
                num("shadowVerticalOffset", 0.),
                ("shadowColor", V::Color(Rgba::rgb(0x00d0ff))),
            ],
        ),
        (
            "Color Overlay",
            vec![
                num("colorization", 1.),
                ("colorizationColor", V::Color(Rgba::rgb(0x2d9cdb))),
            ],
        ),
        (
            "Brightness and Contrast",
            vec![num("brightness", 0.2), num("contrast", 0.2)],
        ),
        ("Mask", vec![on("maskEnabled")]),
    ]
}

/// The properties MultiEffect adds to an item's.
pub fn own_props() -> Vec<PropSpec> {
    let p = |group: &'static str, name: &'static str, label: &'static str, kind: K, default: V| {
        PropSpec {
            name,
            label,
            group,
            kind,
            default,
        }
    };
    let num = |group, name, label, d: f64| p(group, name, label, K::Number, V::Number(d));
    let flag = |group, name, label, d: bool| p(group, name, label, K::Bool, V::Bool(d));
    let color =
        |group, name, label, c: u32| p(group, name, label, K::Color, V::Color(Rgba::rgb(c)));
    let null = || V::Binding(crate::Expr::new("null"));
    vec![
        p("Effect", "source", "Source", K::ItemRef, null()),
        flag("Effect", "autoPaddingEnabled", "Auto padding", true),
        num("Color", "brightness", "Brightness", 0.),
        num("Color", "contrast", "Contrast", 0.),
        num("Color", "saturation", "Saturation", 0.),
        num("Color", "colorization", "Colorization", 0.),
        color("Color", "colorizationColor", "Colorize to", 0xff0000),
        flag("Blur", "blurEnabled", "Enabled", false),
        num("Blur", "blur", "Amount", 0.),
        int_like("Blur", "blurMax", "Max radius", 32.),
        num("Blur", "blurMultiplier", "Multiplier", 0.),
        flag("Shadow", "shadowEnabled", "Enabled", false),
        color("Shadow", "shadowColor", "Color", 0x000000),
        num("Shadow", "shadowBlur", "Blur", 1.),
        num("Shadow", "shadowOpacity", "Opacity", 1.),
        num("Shadow", "shadowHorizontalOffset", "X offset", 0.),
        num("Shadow", "shadowVerticalOffset", "Y offset", 0.),
        num("Shadow", "shadowScale", "Scale", 1.),
        flag("Mask", "maskEnabled", "Enabled", false),
        p("Mask", "maskSource", "Source", K::ItemRef, null()),
        num("Mask", "maskThresholdMin", "Threshold min", 0.),
        num("Mask", "maskThresholdMax", "Threshold max", 1.),
        flag("Mask", "maskInverted", "Inverted", false),
    ]
}

fn int_like(group: &'static str, name: &'static str, label: &'static str, d: f64) -> PropSpec {
    PropSpec {
        name,
        label,
        group,
        kind: K::Number,
        default: V::Number(d),
    }
}

/// The edits that add effect `preset` to `target`: the import if missing, a MultiEffect
/// right after the target filling it, and the target hidden. Returns the effect's id, or
/// why the effect cannot be added.
pub fn add_ops(
    doc: &SceneDocument,
    target: ItemId,
    preset: &str,
) -> Result<(ItemId, Vec<Op>), String> {
    let (_, values) = presets()
        .into_iter()
        .find(|(name, _)| *name == preset)
        .ok_or_else(|| format!("No effect named {preset}."))?;
    effect_ops(doc, target, MULTI_EFFECT, values)
}

/// Whether items of type `info` are 2D effects: MultiEffect itself, or a project
/// component made from one, such as an effect saved by the Effect Composer.
pub fn is_effect_type(info: &crate::TypeInfo) -> bool {
    info.name == MULTI_EFFECT
        || (crate::components::is_component(info)
            && info.prop("blurEnabled").is_some()
            && info.prop("maskSource").is_some()
            && info.prop("source").is_some())
}

/// The edits that add an effect of type `type_name` over `target`, with `values` set on
/// it, and hide `target` so only the effect shows.
pub fn effect_ops(
    doc: &SceneDocument,
    target: ItemId,
    type_name: &str,
    values: Vec<(&str, PropValue)>,
) -> Result<(ItemId, Vec<Op>), String> {
    let item = doc.item(target).ok_or("The item is gone.")?;
    let parent = item
        .parent
        .ok_or("The root item cannot have a 2D effect. Add it to an item inside.")?;
    if crate::Evaluator::new(doc, None).arranges_children(parent) {
        return Err(format!(
            "{} is placed by a layout or positioner, which would place the effect too. Wrap it in an Item first.",
            item.name
        ));
    }
    let index = doc.index_in_parent(target).ok_or("The item is gone.")? + 1;
    let mut ops = Vec::new();
    if type_name == MULTI_EFFECT && !doc.has_import(EFFECTS_MODULE) {
        ops.push(Op::AddImport {
            module: EFFECTS_MODULE.to_string(),
        });
    }
    let base = format!("{}Effect", item.name);
    let mut effect = Item::new(type_name, doc.unique_name(&base))
        .with_prop("source", PropValue::ItemRef(target));
    for (prop, value) in values {
        effect = effect.with_prop(prop, value);
    }
    let id = effect.id;
    ops.push(Op::InsertItem {
        subtree: Subtree::single(effect),
        parent,
        index,
    });
    ops.push(Op::SetFileBinding {
        id,
        name: "anchors.fill".into(),
        value: Some(item.name.clone()),
    });
    ops.push(Op::SetProp {
        id: target,
        state: None,
        prop: "visible".into(),
        value: Some(PropValue::Bool(false)),
    });
    Ok((id, ops))
}

/// The edits that remove `effect` and show its source again.
pub fn remove_ops(doc: &SceneDocument, effect: ItemId) -> Vec<Op> {
    let mut ops = Vec::new();
    if let Some(PropValue::ItemRef(source)) = doc.item(effect).and_then(|i| i.props.get("source")) {
        let others = doc.items().any(|i| {
            i.id != effect
                && i.type_name == MULTI_EFFECT
                && i.props.get("source") == Some(&PropValue::ItemRef(*source))
        });
        if !others && doc.contains(*source) {
            ops.push(Op::SetProp {
                id: *source,
                state: None,
                prop: "visible".into(),
                value: None,
            });
        }
    }
    ops.push(Op::RemoveItem { id: effect });
    ops
}
