//! Qt Quick's animation objects as items: Property, Number and Color animations, the
//! Sequential and Parallel groups that run their child animations in turn or together,
//! Pause, Property Action and Script Action. They are non-visual: Navigator lists them
//! and Properties edits their target, values, duration, loops and easing; they run in
//! Live Preview.

use crate::types::{PropSpec, TypeInfo};
use crate::value::{PropKind as K, PropValue as V, Rgba};

/// The animation types, in library order, with the label the library shows.
pub const TYPES: &[(&str, &str)] = &[
    ("PropertyAnimation", "Property Animation"),
    ("NumberAnimation", "Number Animation"),
    ("ColorAnimation", "Color Animation"),
    ("RotationAnimation", "Rotation Animation"),
    ("SequentialAnimation", "Sequential Animation"),
    ("ParallelAnimation", "Parallel Animation"),
    ("PauseAnimation", "Pause Animation"),
    ("PropertyAction", "Property Action"),
    ("ScriptAction", "Script Action"),
];

/// Whether `type_name` is one of the animation types.
pub fn is_animation(type_name: &str) -> bool {
    TYPES.iter().any(|(name, _)| *name == type_name)
}

/// The signals every animation has.
pub const SIGNALS: &[&str] = &["started", "stopped", "finished"];

/// Easing curves, written with their `Easing.` qualifier.
pub const EASING_TYPES: &[&str] = &[
    "Easing.Linear",
    "Easing.InQuad",
    "Easing.OutQuad",
    "Easing.InOutQuad",
    "Easing.OutInQuad",
    "Easing.InCubic",
    "Easing.OutCubic",
    "Easing.InOutCubic",
    "Easing.OutInCubic",
    "Easing.InQuart",
    "Easing.OutQuart",
    "Easing.InOutQuart",
    "Easing.InQuint",
    "Easing.OutQuint",
    "Easing.InOutQuint",
    "Easing.InSine",
    "Easing.OutSine",
    "Easing.InOutSine",
    "Easing.InExpo",
    "Easing.OutExpo",
    "Easing.InOutExpo",
    "Easing.InCirc",
    "Easing.OutCirc",
    "Easing.InOutCirc",
    "Easing.InElastic",
    "Easing.OutElastic",
    "Easing.InOutElastic",
    "Easing.InBack",
    "Easing.OutBack",
    "Easing.InOutBack",
    "Easing.InBounce",
    "Easing.OutBounce",
    "Easing.InOutBounce",
];

const DIRECTIONS: &[&str] = &["Numerical", "Clockwise", "Counterclockwise", "Shortest"];

pub(crate) fn types() -> Vec<TypeInfo> {
    let p = |group: &'static str, name: &'static str, label: &'static str, kind: K, default: V| {
        PropSpec {
            name,
            label,
            group,
            kind,
            default,
        }
    };
    let null = || V::Binding(crate::Expr::new("null"));
    // What every animation has.
    let common = || {
        vec![
            p("Animation", "running", "Running", K::Bool, V::Bool(false)),
            p("Animation", "paused", "Paused", K::Bool, V::Bool(false)),
            p("Animation", "loops", "Loops", K::Int, V::Int(1)),
            p(
                "Animation",
                "alwaysRunToEnd",
                "Run to end",
                K::Bool,
                V::Bool(false),
            ),
        ]
    };
    let target = || {
        vec![
            p("Target", "target", "Target", K::ItemRef, null()),
            p(
                "Target",
                "property",
                "Property",
                K::String,
                V::String(String::new()),
            ),
        ]
    };
    let timing = || {
        vec![
            p("Timing", "duration", "Duration", K::Int, V::Int(250)),
            p(
                "Timing",
                "easing.type",
                "Easing",
                K::Enum(EASING_TYPES),
                V::Enum("Easing.Linear".into()),
            ),
            p(
                "Timing",
                "easing.amplitude",
                "Amplitude",
                K::Number,
                V::Number(1.),
            ),
            p(
                "Timing",
                "easing.overshoot",
                "Overshoot",
                K::Number,
                V::Number(1.70158),
            ),
            p(
                "Timing",
                "easing.period",
                "Period",
                K::Number,
                V::Number(0.3),
            ),
        ]
    };
    let values = |kind: K, from: V, to: V| {
        vec![
            p("Values", "from", "From", kind, from),
            p("Values", "to", "To", kind, to),
        ]
    };
    let ty = |name: &'static str, container: bool, groups: Vec<Vec<PropSpec>>| TypeInfo {
        name,
        module: "QtQuick",
        container,
        visual: false,
        props: groups.into_iter().flatten().collect(),
    };
    let num_values = || values(K::Number, V::Number(0.), V::Number(0.));
    vec![
        ty(
            "PropertyAnimation",
            false,
            vec![common(), target(), num_values(), timing()],
        ),
        ty(
            "NumberAnimation",
            false,
            vec![common(), target(), num_values(), timing()],
        ),
        ty(
            "ColorAnimation",
            false,
            vec![
                common(),
                target(),
                values(
                    K::Color,
                    V::Color(Rgba::rgb(0x000000)),
                    V::Color(Rgba::rgb(0x000000)),
                ),
                timing(),
            ],
        ),
        ty(
            "RotationAnimation",
            false,
            vec![
                common(),
                target(),
                num_values(),
                vec![p(
                    "Values",
                    "direction",
                    "Direction",
                    K::Enum(DIRECTIONS),
                    V::Enum("Numerical".into()),
                )],
                timing(),
            ],
        ),
        ty("SequentialAnimation", true, vec![common()]),
        ty("ParallelAnimation", true, vec![common()]),
        ty(
            "PauseAnimation",
            false,
            vec![
                common(),
                vec![p("Timing", "duration", "Duration", K::Int, V::Int(250))],
            ],
        ),
        ty(
            "PropertyAction",
            false,
            vec![
                common(),
                target(),
                vec![p(
                    "Values",
                    "value",
                    "Value",
                    K::String,
                    V::String(String::new()),
                )],
            ],
        ),
        ty(
            "ScriptAction",
            false,
            vec![
                common(),
                vec![p(
                    "Script",
                    "scriptName",
                    "Script name",
                    K::String,
                    V::String(String::new()),
                )],
            ],
        ),
    ]
}
