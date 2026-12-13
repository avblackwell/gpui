//! The scene document model.
//!
//! A [`SceneDocument`] is a flat arena of [`Item`]s keyed by stable [`ItemId`]s, with
//! typed base property values and named [`State`]s that override them. It is only ever
//! changed through primitive [`Op`]s, each of which returns its own inverse when applied,
//! so undo is replaying inverses. [`History`] records committed edits and [`Gesture`]
//! covers edits that span many input events, such as drags. [`SceneDocument::to_qml`] and
//! [`SceneDocument::from_qml`] save and load it as QML.
//!
//! This crate has no GPUI dependency; the editor wraps it in a GPUI entity.

pub mod animation;
mod annotation;
pub mod catalog;
pub mod components;
pub mod controls;
pub mod diagnostics;
mod document;
mod easing;
mod effect;
pub mod eval;
mod history;
mod id;
pub mod files;
pub mod list_model;
mod logic;
pub mod logic_helper;
pub mod multi_effect;
mod op;
pub mod placeholder;
mod qml;
pub mod rich_text;
pub mod sample;
pub mod studio_shapes;
mod timeline;
mod transition;
mod types;
mod value;
pub mod view_path;

pub use annotation::{Annotation, Comment, FileAnnotation, ReviewStatus};
pub use document::{EditorFlags, Item, SceneDocument, State, STATE_GROUP};
pub use easing::{
    bezier_value, format_easing, named_types, named_value, parse_easing, CurvePoint, EditableCurve,
    Handle, SPLINE, STEP,
};
pub use effect::{DesignEffect, Shadow, DESIGN_EFFECTS_MODULE};
pub use eval::{Evaluator, Value};
pub use history::{Gesture, History, Position, Restored, COALESCE_WINDOW};
pub use id::{ConnectionId, ItemId, StateId, TimelineId, TransitionId};
pub use logic::{
    check_js, default_value, handler_name, js_string, parse_js_string, signal_of, signals, Action,
    Compare, Comparison, Connection, ConnectionTarget, CustomProperty, Handler, JsProblem,
    Statement, CUSTOM_PROPERTY_TYPES,
};
pub use op::{Applied, Changes, Op, OpError, Subtree, Transaction};
pub use qml::{
    Fragment, LoadError, Loaded, RemoveModuleError, FILE_EXTENSION, OFFERED_MODULES, SEVERAL_ITEMS,
};
pub use timeline::{
    interpolate, same_frame, Keyframe, KeyframeGroup, StateTimeline, Timeline, TimelineAnimation,
};
pub use transition::{Animation, AnimationKind, Easing, StateMatch, Transition};
pub use types::{PropSpec, TypeInfo, TypeRegistry};
pub use value::{Expr, PropKind, PropValue, Rect, Rgba, Vec2};

/// Name of a property, such as `x` or `border.color`.
pub type PropName = String;
/// Name of an item type, such as `Rectangle`. A key into the [`TypeRegistry`].
pub type TypeName = String;
