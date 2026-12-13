//! `DesignEffect` objects: reading them into [`DesignEffect`]s and writing edited ones.
//!
//! ```qml
//! DesignEffect {
//!     layerBlurRadius: 2
//!     effects: [
//!         DesignDropShadow { blur: 8; offsetY: 2; color: "#40000000" }
//!     ]
//! }
//! ```
//!
//! Objects with anything else inside (comments, bindings) are kept as text.

use super::syntax::{MemberKind, Node, Object, Value};
use super::write::INDENT;
use super::{format_number, quote};
use crate::effect::default_shadow_color;
use crate::{DesignEffect, Rgba, Shadow};

pub(crate) fn is_design_effect(type_name: &str) -> bool {
    type_name.rsplit('.').next() == Some("DesignEffect")
}

/// The members of an object as `name: raw` pairs; `None` if it holds anything else.
fn plain_members<'a>(nodes: &'a [Node<'a>]) -> Option<Vec<(&'a str, &'a Value<'a>)>> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Blank => {}
            Node::Comment { .. } => return None,
            Node::Member(member) => match &member.kind {
                MemberKind::Property { name, value } => out.push((*name, value)),
                _ => return None,
            },
        }
    }
    Some(out)
}

fn number(value: &Value<'_>) -> Option<f64> {
    match value {
        Value::Expr(raw) => raw.trim().parse().ok(),
        _ => None,
    }
}

fn boolean(value: &Value<'_>) -> Option<bool> {
    match value {
        Value::Expr(raw) => match raw.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn color(value: &Value<'_>) -> Option<Rgba> {
    match value {
        Value::Expr(raw) => {
            let raw = raw.trim();
            Rgba::from_hex(raw.strip_prefix('"')?.strip_suffix('"')?)
        }
        _ => None,
    }
}

fn read_shadow(object: &Object<'_>) -> Option<Shadow> {
    let inner = match object.type_name.rsplit('.').next()? {
        "DesignDropShadow" => false,
        "DesignInnerShadow" => true,
        _ => return None,
    };
    let mut shadow = Shadow::new(inner);
    for (name, value) in plain_members(&object.nodes)? {
        match name {
            "blur" => shadow.blur = number(value)?,
            "offsetX" => shadow.offset_x = number(value)?,
            "offsetY" => shadow.offset_y = number(value)?,
            "spread" => shadow.spread = number(value)?,
            "color" => shadow.color = color(value)?,
            "visible" => shadow.visible = boolean(value)?,
            "showBehind" => shadow.show_behind = boolean(value)?,
            _ => return None,
        }
    }
    Some(shadow)
}

/// The effect an object describes. `None` if it holds anything the model does not cover.
pub(crate) fn read_effect(object: &Object<'_>) -> Option<DesignEffect> {
    let mut effect = DesignEffect::default();
    for (name, value) in plain_members(&object.nodes)? {
        match name {
            "layerBlurRadius" => effect.layer_blur = number(value)?,
            "layerBlurVisible" => effect.layer_blur_visible = boolean(value)?,
            "backgroundBlurRadius" => effect.background_blur = number(value)?,
            "backgroundBlurVisible" => effect.background_blur_visible = boolean(value)?,
            "backgroundLayer" => match value {
                Value::Expr(raw) if raw.trim() != "null" => {
                    effect.background_layer = Some(raw.trim().to_string())
                }
                Value::Expr(_) => {}
                _ => return None,
            },
            "effects" => {
                let nodes = match value {
                    Value::Array(nodes) => nodes,
                    _ => return None,
                };
                for node in nodes {
                    match node {
                        Node::Blank => {}
                        Node::Member(member) => match &member.kind {
                            MemberKind::Object(object) => effect.shadows.push(read_shadow(object)?),
                            _ => return None,
                        },
                        Node::Comment { .. } => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    Some(effect)
}

/// `effect` as a `DesignEffect` object starting at the cursor, `depth` levels in, ending
/// after its closing brace. Only values that differ from the defaults are written.
pub(crate) fn write_effect(effect: &DesignEffect, depth: usize) -> String {
    let pad = |depth: usize| INDENT.repeat(depth);
    let defaults = DesignEffect::default();
    let mut lines = Vec::new();
    if effect.layer_blur != defaults.layer_blur {
        lines.push(format!(
            "layerBlurRadius: {}",
            format_number(effect.layer_blur)
        ));
    }
    if !effect.layer_blur_visible {
        lines.push("layerBlurVisible: false".to_string());
    }
    if effect.background_blur != defaults.background_blur {
        lines.push(format!(
            "backgroundBlurRadius: {}",
            format_number(effect.background_blur)
        ));
    }
    if !effect.background_blur_visible {
        lines.push("backgroundBlurVisible: false".to_string());
    }
    if let Some(layer) = &effect.background_layer {
        lines.push(format!("backgroundLayer: {layer}"));
    }
    let mut out = String::from("DesignEffect {\n");
    for line in &lines {
        out.push_str(&format!("{}{line}\n", pad(depth + 1)));
    }
    if !effect.shadows.is_empty() {
        out.push_str(&format!("{}effects: [\n", pad(depth + 1)));
        for (i, shadow) in effect.shadows.iter().enumerate() {
            let base = Shadow::new(shadow.inner);
            let mut parts = Vec::new();
            let mut num = |name: &str, value: f64, default: f64| {
                if value != default {
                    parts.push(format!("{name}: {}", format_number(value)));
                }
            };
            num("blur", shadow.blur, base.blur);
            num("offsetX", shadow.offset_x, base.offset_x);
            num("offsetY", shadow.offset_y, base.offset_y);
            num("spread", shadow.spread, base.spread);
            if shadow.color != default_shadow_color() {
                parts.push(format!("color: {}", quote(&shadow.color.to_hex())));
            }
            if !shadow.visible {
                parts.push("visible: false".into());
            }
            if !shadow.inner && !shadow.show_behind {
                parts.push("showBehind: false".into());
            }
            let comma = if i + 1 < effect.shadows.len() {
                ","
            } else {
                ""
            };
            if parts.is_empty() {
                out.push_str(&format!(
                    "{}{} {{}}{comma}\n",
                    pad(depth + 2),
                    shadow.type_name()
                ));
            } else {
                out.push_str(&format!("{}{} {{\n", pad(depth + 2), shadow.type_name()));
                for part in parts {
                    out.push_str(&format!("{}{part}\n", pad(depth + 3)));
                }
                out.push_str(&format!("{}}}{comma}\n", pad(depth + 2)));
            }
        }
        out.push_str(&format!("{}]\n", pad(depth + 1)));
    }
    out.push_str(&format!("{}}}", pad(depth)));
    out
}
