//! Qt Design Studio's logic helpers, from `QtQuick.Studio.LogicHelper`: non-visual
//! objects that turn inputs into outputs for bindings. And, Or and Not combine flags;
//! the Min Max, Range and String mappers clamp, rescale and format numbers; Bidirectional
//! Binding keeps two properties of two objects in step.

use crate::types::{PropSpec, TypeInfo};
use crate::value::{PropKind, PropValue};

pub const LOGIC_HELPER_MODULE: &str = "QtQuick.Studio.LogicHelper";

/// The logic helper types, in library order, with the label the library shows.
pub const TYPES: &[(&str, &str)] = &[
    ("AndOperator", "And Operator"),
    ("OrOperator", "Or Operator"),
    ("NotOperator", "Not Operator"),
    ("BidirectionalBinding", "Bidirectional Binding"),
    ("MinMaxMapper", "Min Max Mapper"),
    ("RangeMapper", "Range Mapper"),
    ("StringMapper", "String Mapper"),
];

/// The read-only properties a helper computes from its inputs.
pub fn outputs(type_name: &str) -> &'static [&'static str] {
    match type_name {
        "AndOperator" | "OrOperator" | "NotOperator" | "RangeMapper" => &["output"],
        "MinMaxMapper" => &["output", "outOfRange", "aboveMaximum", "belowMinimum"],
        "StringMapper" => &["text"],
        _ => &[],
    }
}

pub fn is_output(type_name: &str, prop: &str) -> bool {
    outputs(type_name).contains(&prop)
}

/// The helpers' type descriptions: inputs only, since outputs cannot be set.
pub(crate) fn types() -> Vec<TypeInfo> {
    use PropKind as K;
    use PropValue as V;
    let p = |group: &'static str,
             name: &'static str,
             label: &'static str,
             kind: PropKind,
             default: PropValue| PropSpec {
        name,
        label,
        group,
        kind,
        default,
    };
    let flag = |group, name, label| p(group, name, label, K::Bool, V::Bool(false));
    let num = |group, name, label, d: f64| p(group, name, label, K::Number, V::Number(d));
    let null = || V::Binding(crate::Expr::new("null"));
    let ty = |name: &'static str, props: Vec<PropSpec>| TypeInfo {
        name,
        module: LOGIC_HELPER_MODULE,
        container: false,
        visual: false,
        props,
    };
    vec![
        ty(
            "AndOperator",
            vec![
                flag("And Operator", "input01", "Input 01"),
                flag("And Operator", "input02", "Input 02"),
            ],
        ),
        ty(
            "OrOperator",
            vec![
                flag("Or Operator", "input01", "Input 01"),
                flag("Or Operator", "input02", "Input 02"),
            ],
        ),
        ty("NotOperator", vec![flag("Not Operator", "input", "Input")]),
        ty(
            "BidirectionalBinding",
            vec![
                p(
                    "Bidirectional Binding",
                    "target01",
                    "Target 01",
                    K::ItemRef,
                    null(),
                ),
                p(
                    "Bidirectional Binding",
                    "property01",
                    "Property 01",
                    K::String,
                    V::String(String::new()),
                ),
                p(
                    "Bidirectional Binding",
                    "target02",
                    "Target 02",
                    K::ItemRef,
                    null(),
                ),
                p(
                    "Bidirectional Binding",
                    "property02",
                    "Property 02",
                    K::String,
                    V::String(String::new()),
                ),
            ],
        ),
        ty(
            "MinMaxMapper",
            vec![
                num("Min Max Mapper", "input", "Input", 0.),
                num("Min Max Mapper", "minimum", "Minimum", 0.),
                num("Min Max Mapper", "maximum", "Maximum", 100.),
            ],
        ),
        ty(
            "RangeMapper",
            vec![
                num("Range Mapper", "input", "Input", 0.),
                num("Range Mapper", "inputMinimum", "Input minimum", 0.),
                num("Range Mapper", "inputMaximum", "Input maximum", 100.),
                num("Range Mapper", "outputMinimum", "Output minimum", 0.),
                num("Range Mapper", "outputMaximum", "Output maximum", 100.),
            ],
        ),
        ty(
            "StringMapper",
            vec![
                num("String Mapper", "input", "Input", 0.),
                p("String Mapper", "decimals", "Decimals", K::Int, V::Int(2)),
            ],
        ),
    ]
}
