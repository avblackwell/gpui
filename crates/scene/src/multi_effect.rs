//! Qt Quick's `MultiEffect`. The editor no longer adds or draws 2D effects, since designs
//! run without Qt and its runtime cannot play them back, but files that use one still open
//! and save unchanged: the type stays known so its properties read, show and write as
//! plain values.

use crate::types::PropSpec;
use crate::value::{PropKind as K, PropValue as V, Rgba};

pub const MULTI_EFFECT: &str = "MultiEffect";
pub const EFFECTS_MODULE: &str = "QtQuick.Effects";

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
