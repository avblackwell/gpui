//! Live evaluation of the scene: binding expressions, anchors and layouts.
//!
//! An [`Evaluator`] answers "what value does this property have right now" for one
//! document and editing state. Literal values come from the model, bindings are parsed
//! and evaluated (literals, `qsTr()`, property references, arithmetic, comparisons, the
//! ternary and a few `Math`, `Qt` and string functions), and geometry follows QtQuick's
//! rules for anchors, positioners (`Row`, `Column`, `Grid`) and layouts (`RowLayout`,
//! `ColumnLayout`, `GridLayout`). Anything outside that subset evaluates to
//! [`Value::Undefined`] and the caller falls back to the type default.
//!
//! Results are cached for the evaluator's lifetime, so make a new one after each edit.
//! Binding loops are cut: a property that depends on itself reads as undefined.

mod colors;
mod expr;

/// Whether `source` parses as a binding expression.
pub(crate) fn parse_expr(source: &str) -> Option<()> {
    expr::parse(source).map(|_| ())
}
mod layout;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub use colors::parse_color;
pub use layout::Font;

use crate::{Expr, ItemId, PropValue, Rgba, SceneDocument, StateId, TimelineId, Vec2};
use expr::Ast;
use layout::Placement;

/// Globals named with this prefix and a `qsTr` source text or `qsTrId` id are what those
/// calls return: the translation in the language being previewed.
pub const TRANSLATION_PREFIX: &str = "tr:";

/// An item's `gradient: Gradient { ... }`, as read from the file: a Rectangle's
/// `Gradient`, or a Qt Quick Shapes `LinearGradient`, `RadialGradient` or
/// `ConicalGradient` on a Studio Components shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// For a plain `Gradient`, whether it runs left to right.
    pub horizontal: bool,
    pub stops: Vec<GradientStop>,
    pub kind: GradientKind,
}

/// Which gradient object, with its geometry as written. Positions are in the item's own
/// coordinates and angles in degrees, as in Qt Quick Shapes.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum GradientKind {
    /// `Gradient`, vertical unless `horizontal`.
    #[default]
    Plain,
    /// `LinearGradient` from `(x1, y1)` to `(x2, y2)`.
    Linear {
        x1: Expr,
        y1: Expr,
        x2: Expr,
        y2: Expr,
    },
    /// `RadialGradient` around a centre, with the focal point at the centre.
    Radial {
        center_x: Expr,
        center_y: Expr,
        center_radius: Expr,
    },
    /// `ConicalGradient` sweeping round a centre from `angle`, counter-clockwise from 3
    /// o'clock.
    Conical {
        center_x: Expr,
        center_y: Expr,
        angle: Expr,
    },
}

impl GradientKind {
    /// The QML type that writes this kind.
    pub fn type_name(&self) -> &'static str {
        match self {
            GradientKind::Plain => "Gradient",
            GradientKind::Linear { .. } => "LinearGradient",
            GradientKind::Radial { .. } => "RadialGradient",
            GradientKind::Conical { .. } => "ConicalGradient",
        }
    }

    /// The geometry properties, as `(name, value)`, in the order they are written.
    pub fn props(&self) -> Vec<(&'static str, &Expr)> {
        match self {
            GradientKind::Plain => vec![],
            GradientKind::Linear { x1, y1, x2, y2 } => {
                vec![("x1", x1), ("y1", y1), ("x2", x2), ("y2", y2)]
            }
            GradientKind::Radial {
                center_x,
                center_y,
                center_radius,
            } => vec![
                ("centerX", center_x),
                ("centerY", center_y),
                ("centerRadius", center_radius),
                ("focalX", center_x),
                ("focalY", center_y),
            ],
            GradientKind::Conical {
                center_x,
                center_y,
                angle,
            } => vec![
                ("centerX", center_x),
                ("centerY", center_y),
                ("angle", angle),
            ],
        }
    }
}

/// A gradient's geometry, evaluated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientGeometry {
    Plain { horizontal: bool },
    Linear { from: (f64, f64), to: (f64, f64) },
    Radial { center: (f64, f64), radius: f64 },
    Conical { center: (f64, f64), angle: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GradientStop {
    pub position: Expr,
    pub color: Expr,
}

/// One of an item's anchor lines, such as `parent.top`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorLine {
    Left,
    Right,
    HorizontalCenter,
    Top,
    Bottom,
    VerticalCenter,
}

impl AnchorLine {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Self::Left,
            "right" => Self::Right,
            "horizontalCenter" => Self::HorizontalCenter,
            // The baseline is approximated by the top edge.
            "top" | "baseline" => Self::Top,
            "bottom" => Self::Bottom,
            "verticalCenter" => Self::VerticalCenter,
            _ => return None,
        })
    }
}

/// The result of evaluating a property or expression.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Number(f64),
    Bool(bool),
    String(String),
    Color(Rgba),
    /// An enum value by name, such as `AlignHCenter`, or several joined by `|`.
    Enum(String),
    Item(ItemId),
    /// A property group of an item, such as `font` in `title.font.pixelSize`.
    Group(ItemId, String),
    Anchor(ItemId, AnchorLine),
    /// A capitalized name such as `Math`, `Qt` or `Text`.
    Namespace(String),
    Array(Vec<Value>),
}

/// Formats like JavaScript: no trailing `.0` on whole numbers.
fn js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0. { "Infinity" } else { "-Infinity" }.into()
    } else if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

impl Value {
    pub fn is_undefined(&self) -> bool {
        matches!(self, Value::Undefined)
    }

    /// JavaScript's `Number(value)`.
    pub fn to_number(&self) -> f64 {
        match self {
            Value::Number(n) => *n,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Null => 0.,
            Value::String(s) => {
                let s = s.trim();
                if s.is_empty() {
                    0.
                } else {
                    s.parse().unwrap_or(f64::NAN)
                }
            }
            _ => f64::NAN,
        }
    }

    /// A finite number, if the value converts to one.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Undefined => None,
            other => Some(other.to_number()).filter(|n| n.is_finite()),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Number(n) => *n != 0. && !n.is_nan(),
            Value::Bool(b) => *b,
            Value::String(s) => !s.is_empty(),
            _ => true,
        }
    }

    /// JavaScript's `String(value)`, with colors as QML prints them.
    pub fn to_text(&self) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Number(n) => js_number(*n),
            Value::Bool(b) => b.to_string(),
            Value::String(s) | Value::Enum(s) => s.clone(),
            Value::Color(c) => c.to_hex(),
            Value::Array(items) => items
                .iter()
                .map(Value::to_text)
                .collect::<Vec<_>>()
                .join(","),
            Value::Item(_) | Value::Group(..) | Value::Anchor(..) | Value::Namespace(_) => {
                "[object]".into()
            }
        }
    }

    /// The text of a string-like value; `None` when undefined.
    pub fn as_text(&self) -> Option<String> {
        (!self.is_undefined()).then(|| self.to_text())
    }

    pub fn to_color(&self) -> Option<Rgba> {
        match self {
            Value::Color(c) => Some(*c),
            Value::String(s) => parse_color(s),
            _ => None,
        }
    }

    fn from_prop(value: &PropValue) -> Self {
        match value {
            PropValue::Number(n) => Value::Number(*n),
            PropValue::Int(n) => Value::Number(*n as f64),
            PropValue::Bool(b) => Value::Bool(*b),
            PropValue::String(s) | PropValue::Url(s) => Value::String(s.clone()),
            PropValue::Color(c) => Value::Color(*c),
            PropValue::Enum(name) => Value::Enum(name.clone()),
            PropValue::ItemRef(id) => Value::Item(*id),
            // Points, sizes and rects are rare in bindings; bindings are handled by the
            // caller.
            PropValue::Point(_) | PropValue::Size(_) | PropValue::Rect(_) => Value::Undefined,
            PropValue::Binding(_) => Value::Undefined,
        }
    }

    fn loose_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => true,
            (Value::Undefined | Value::Null, _) | (_, Value::Undefined | Value::Null) => false,
            (Value::Color(a), b) | (b, Value::Color(a)) => b.to_color() == Some(*a),
            (Value::String(a) | Value::Enum(a), Value::String(b) | Value::Enum(b)) => a == b,
            (Value::Item(a), Value::Item(b)) => a == b,
            (Value::Number(_) | Value::Bool(_) | Value::String(_), _) => {
                self.to_number() == other.to_number()
            }
            (a, b) => a == b,
        }
    }
}

/// Measures text for implicit sizes. The editor supplies one backed by its text system;
/// [`ApproximateMeasure`] is a font-free stand-in for tests.
pub trait TextMeasure {
    /// The size of `text` in `font`, wrapped at `wrap_width` if given.
    fn measure(&self, text: &str, font: &Font, wrap_width: Option<f64>) -> Vec2;

    /// The size in pixels of the picture an Image's `source` names, if it can be read.
    fn image_size(&self, _source: &str) -> Option<Vec2> {
        None
    }

    /// What `function` from the JavaScript file `file` (as the file's
    /// `import "file.js" as Name` names it) returns for `args`, if it can be run.
    fn call_script(&self, _file: &str, _function: &str, _args: &[Value]) -> Option<Value> {
        None
    }
}

/// Assumes every character is 0.55 em wide and wraps at character boundaries.
pub struct ApproximateMeasure;

impl TextMeasure for ApproximateMeasure {
    fn measure(&self, text: &str, font: &Font, wrap_width: Option<f64>) -> Vec2 {
        let advance = font.pixel_size * 0.55;
        let mut width: f64 = 0.;
        let mut lines = 0usize;
        for line in text.split('\n') {
            let line_width = line.chars().count() as f64 * advance;
            match wrap_width {
                Some(wrap) if wrap > 0. && line_width > wrap => {
                    lines += (line_width / wrap).ceil() as usize;
                    width = width.max(wrap);
                }
                _ => {
                    lines += 1;
                    width = width.max(line_width);
                }
            }
        }
        Vec2 {
            x: width.ceil(),
            y: lines as f64 * font.line_height(),
        }
    }
}

/// Evaluates one document in one editing state. See the module docs.
pub struct Evaluator<'a> {
    doc: &'a SceneDocument,
    state: Option<StateId>,
    measure: &'a dyn TextMeasure,
    names: HashMap<&'a str, ItemId>,
    /// A timeline and frame whose animated values win over everything else.
    timeline: Option<(TimelineId, f64)>,
    /// Values that win over the document's, such as a previewed root size.
    overrides: HashMap<(ItemId, String), PropValue>,
    /// ListModels' elements as code left them, in place of the file's.
    lists: HashMap<ItemId, Vec<crate::list_model::ListElement>>,
    values: RefCell<HashMap<(ItemId, String), Value>>,
    /// Width (`true`) or height of each item before anchors and layouts.
    sizes: RefCell<HashMap<(ItemId, bool), f64>>,
    /// Position and length along each axis (`true` for horizontal).
    geometry: RefCell<HashMap<(ItemId, bool), (f64, f64)>>,
    arranged: RefCell<HashMap<ItemId, Rc<HashMap<ItemId, Placement>>>>,
    /// What is being computed right now, to cut binding loops.
    busy: RefCell<HashSet<(ItemId, &'static str, String)>>,
    /// Heights of each window's or page's `menuBar`, `header` and `footer`.
    bars: RefCell<HashMap<ItemId, [f64; 3]>>,
    /// Each item's parts as documents of their own, see [`Evaluator::bar_document`].
    parts: RefCell<HashMap<(ItemId, String), Option<SceneDocument>>>,
    /// Names declared in code kept as text, see [`SceneDocument::kept_names`].
    kept: std::cell::OnceCell<HashSet<String>>,
    /// How many times a loop was cut, see [`Evaluator::keeps`].
    loops: std::cell::Cell<usize>,
    /// Component instances' sizes worked out from the values they pass.
    instances: RefCell<HashMap<ItemId, Option<Vec2>>>,
}

impl<'a> Evaluator<'a> {
    pub fn new(doc: &'a SceneDocument, state: Option<StateId>) -> Self {
        Self::with_measure(doc, state, &ApproximateMeasure)
    }

    pub fn with_measure(
        doc: &'a SceneDocument,
        state: Option<StateId>,
        measure: &'a dyn TextMeasure,
    ) -> Self {
        Self {
            doc,
            state,
            measure,
            names: doc
                .items()
                .map(|item| (item.name.as_str(), item.id))
                .collect(),
            timeline: None,
            overrides: HashMap::new(),
            lists: HashMap::new(),
            values: RefCell::default(),
            sizes: RefCell::default(),
            geometry: RefCell::default(),
            arranged: RefCell::default(),
            busy: RefCell::default(),
            bars: RefCell::default(),
            parts: RefCell::default(),
            kept: std::cell::OnceCell::new(),
            instances: RefCell::default(),
            loops: std::cell::Cell::new(0),
        }
    }

    /// Shows `timeline`'s animated values at `frame`, as the canvas does while a timeline
    /// is applied.
    pub fn with_timeline(mut self, timeline: Option<TimelineId>, frame: f64) -> Self {
        self.timeline = timeline.map(|t| (t, frame));
        self
    }

    /// Gives a root that has no size of its own on an axis [`DEFAULT_ROOT_SIZE`] there:
    /// when it would be empty, or when it leaves its size to its parent and its children
    /// stretch to fill it, as a form does (`Page` in a `.ui.qml` with a `StackView`
    /// anchored to its edges). The document is not changed.
    pub fn with_default_root_size(mut self) -> Self {
        let root = self.doc.root();
        let size = self.geometry(root).size;
        let children: Vec<ItemId> = self
            .doc
            .item(root)
            .map(|item| item.children.clone())
            .unwrap_or_default();
        let to_parent = |child: ItemId, name: &str| {
            self.doc
                .file_binding(child, &format!("anchors.{name}"))
                .is_some_and(|expr| expr.source.trim().starts_with("parent"))
        };
        let stretched = |edges: [&str; 2]| {
            children.iter().any(|&child| {
                to_parent(child, "fill") || edges.iter().all(|edge| to_parent(child, edge))
            })
        };
        let mut changed = false;
        for (prop, len, default, edges) in [
            ("width", size.x, DEFAULT_ROOT_SIZE.x, ["left", "right"]),
            ("height", size.y, DEFAULT_ROOT_SIZE.y, ["top", "bottom"]),
        ] {
            let key = (root, prop.to_string());
            let no_size = !self.is_declared(root, prop)
                && !self.is_declared(root, &format!("implicit{}", &capitalized(prop)));
            let wanted = len < 1. || (no_size && len < default && stretched(edges));
            if wanted && !self.overrides.contains_key(&key) {
                self.overrides.insert(key, PropValue::Number(default));
                changed = true;
            }
        }
        if changed {
            self.values.borrow_mut().clear();
            self.sizes.borrow_mut().clear();
            self.geometry.borrow_mut().clear();
            self.arranged.borrow_mut().clear();
            self.bars.borrow_mut().clear();
            self.parts.borrow_mut().clear();
            self.instances.borrow_mut().clear();
        }
        self
    }

    /// Shows `value` for `prop` of `id` without changing the document, as the canvas does
    /// to preview the root at another size.
    pub fn with_override(mut self, id: ItemId, prop: &str, value: PropValue) -> Self {
        self.overrides.insert((id, prop.to_string()), value);
        self
    }

    /// Shows `elements` as the ListModel `id`'s, as a running design that changed them.
    pub fn with_list(mut self, id: ItemId, elements: Vec<crate::list_model::ListElement>) -> Self {
        self.lists.insert(id, elements);
        self
    }

    fn animated(&self, id: ItemId, prop: &str) -> Option<PropValue> {
        if let Some(value) = self.overrides.get(&(id, prop.to_string())) {
            return Some(value.clone());
        }
        let (timeline, frame) = self.timeline?;
        self.doc.animated_value(timeline, frame, id, prop)
    }

    /// How this evaluator measures text.
    pub fn measure(&self) -> &'a dyn TextMeasure {
        self.measure
    }

    /// The rows a view shows: for each, its model's roles plus `index` (and `modelData`
    /// for a number or array model), named as a delegate sees them, bare and as `model.*`.
    /// Inline models and ListModel items give their elements; a number gives that many
    /// rows.
    pub fn model_rows(&self, view: ItemId) -> Vec<HashMap<String, PropValue>> {
        const LIMIT: usize = 200;
        let to_prop = |value: Value| match value {
            Value::Number(n) => PropValue::Number(n),
            Value::Bool(b) => PropValue::Bool(b),
            Value::Color(c) => PropValue::Color(c),
            other => PropValue::String(other.to_text()),
        };
        let row = |index: usize, roles: Vec<(String, PropValue)>| {
            let mut out = HashMap::new();
            out.insert("index".to_string(), PropValue::Number(index as f64));
            out.insert("model.index".to_string(), PropValue::Number(index as f64));
            for (role, value) in roles {
                out.insert(format!("model.{role}"), value.clone());
                out.insert(role, value);
            }
            out
        };
        let elements = |elements: &[crate::list_model::ListElement]| {
            elements
                .iter()
                .take(LIMIT)
                .enumerate()
                .map(|(i, element)| {
                    let roles = element
                        .iter()
                        .map(|(role, source)| (role.clone(), to_prop(self.eval(view, source))))
                        .collect();
                    row(i, roles)
                })
                .collect()
        };
        if let Some(inline) = self.doc.inline_model(view) {
            return elements(inline);
        }
        // A model named but not in the file, such as placeholder data.
        if let Some(PropValue::Binding(expr)) =
            self.doc.item(view).and_then(|item| item.props.get("model"))
        {
            let name = expr.source.trim();
            if let Some(found) = self.doc.models().get(name) {
                if !self.names.contains_key(name) {
                    return elements(found);
                }
            }
        }
        let value = self.raw(view, "model");
        match value {
            Value::Item(model) => match self.lists.get(&model) {
                Some(list) => elements(list),
                None => self
                    .doc
                    .list_elements(model)
                    .map(elements)
                    .unwrap_or_default(),
            },
            Value::Number(n) if n.is_finite() && n > 0. => (0..(n as usize).min(LIMIT))
                .map(|i| row(i, vec![("modelData".into(), PropValue::Number(i as f64))]))
                .collect(),
            Value::Array(values) => values
                .into_iter()
                .take(LIMIT)
                .enumerate()
                .map(|(i, v)| row(i, vec![("modelData".into(), to_prop(v))]))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn document(&self) -> &'a SceneDocument {
        self.doc
    }

    /// Runs `f` unless the same computation is already running further up the stack, in
    /// which case it returns `fallback`.
    /// Whether a result worked out since `loops_before` cuts were counted can be cached:
    /// not when a loop was cut inside a computation that is still running, since that
    /// one may settle the value once it finishes, as a Column's child whose `y` the
    /// Column is working out.
    pub(super) fn loops_now(&self) -> usize {
        self.loops.get()
    }

    pub(super) fn keeps(&self, loops_before: usize) -> bool {
        self.loops.get() == loops_before || self.busy.borrow().is_empty()
    }

    fn guarded<T>(
        &self,
        key: (ItemId, &'static str, &str),
        fallback: impl FnOnce() -> T,
        f: impl FnOnce() -> T,
    ) -> T {
        let key = (key.0, key.1, key.2.to_string());
        if !self.busy.borrow_mut().insert(key.clone()) {
            self.loops.set(self.loops.get() + 1);
            return fallback();
        }
        let out = f();
        self.busy.borrow_mut().remove(&key);
        out
    }

    /// The model value (state override, then base value) or file binding of `prop`, if
    /// it is set in this context.
    fn declared(&self, id: ItemId, prop: &str) -> Option<Value> {
        let item = self.doc.item(id)?;
        if let Some(value) = self.animated(id, prop) {
            return Some(match value {
                PropValue::Binding(expr) => self.eval(id, &expr.source),
                value => Value::from_prop(&value),
            });
        }
        // The state's own change, then those of the states it extends, then base.
        let key = (id, prop.to_string());
        let model = self
            .doc
            .state_chain(self.state)
            .into_iter()
            .find_map(|state| self.doc.state(state)?.overrides.get(&key))
            .or_else(|| item.props.get(prop));
        match model {
            Some(PropValue::Binding(expr)) => Some(self.eval(id, &expr.source)),
            Some(value) => Some(Value::from_prop(value)),
            None => self
                .doc
                .file_binding(id, prop)
                .map(|expr| self.eval(id, &expr.source)),
        }
    }

    /// Whether `prop` has a value in this context rather than its type default.
    pub fn is_declared(&self, id: ItemId, prop: &str) -> bool {
        self.animated(id, prop).is_some()
            || self.doc.is_set(id, prop, None)
            || self.doc.is_set(id, prop, self.state)
            || self.doc.inherited_from(id, prop, self.state).is_some()
            || self.doc.file_binding(id, prop).is_some()
    }

    /// The value of `prop` ignoring anchors and layouts: declared, else the type default.
    fn raw(&self, id: ItemId, prop: &str) -> Value {
        if let Some(value) = self.values.borrow().get(&(id, prop.to_string())) {
            return value.clone();
        }
        let value = self.guarded(
            (id, "value", prop),
            || Value::Undefined,
            || {
                if let Some(value) = self.logic_output(id, prop) {
                    return value;
                }
                let declared = self.declared(id, prop).filter(|v| !v.is_undefined());
                // A delegate's `required property string name` is given its model role.
                let required = || {
                    self.doc
                        .custom_property(id, prop)
                        .filter(|c| c.value.is_none())
                        .and_then(|_| self.doc.global(prop))
                        .map(Value::from_prop)
                };
                declared.or_else(required).unwrap_or_else(|| {
                    self.doc
                        .type_info(id)
                        .and_then(|info| info.prop(prop))
                        .map_or(Value::Undefined, |spec| Value::from_prop(&spec.default))
                })
            },
        );
        self.values
            .borrow_mut()
            .insert((id, prop.to_string()), value.clone());
        value
    }

    /// The current value of `prop` on `id`. Geometry (`x`, `y`, `width`, `height`) comes
    /// from [`Evaluator::geometry`], so it includes anchors and layouts.
    pub fn value(&self, id: ItemId, prop: &str) -> Value {
        match prop {
            "x" => Value::Number(self.axis(id, true).0),
            "y" => Value::Number(self.axis(id, false).0),
            "width" => Value::Number(self.axis(id, true).1),
            "height" => Value::Number(self.axis(id, false).1),
            "implicitWidth" => Value::Number(self.implicit_size(id, None).x),
            "implicitHeight" => Value::Number(self.implicit_size(id, None).y),
            _ => match self.raw(id, prop) {
                Value::Undefined if is_builtin_prop(prop) => self.builtin(id, prop),
                Value::Undefined if prop == "count" => self.list_count(id),
                value => value,
            },
        }
    }

    /// A ListModel's `count`: how many elements it has, as code left them.
    fn list_count(&self, id: ItemId) -> Value {
        let is_model = self
            .doc
            .item(id)
            .is_some_and(|item| item.type_name == crate::list_model::LIST_MODEL);
        if !is_model {
            return Value::Undefined;
        }
        let n = match self.lists.get(&id) {
            Some(list) => list.len(),
            None => self.doc.list_elements(id).map_or(0, <[_]>::len),
        };
        Value::Number(n as f64)
    }

    /// What an Item's or a Control's own property reads when the file does not set it,
    /// as in a template's `implicitWidth: implicitBackgroundWidth + leftInset + rightInset`.
    fn builtin(&self, id: ItemId, prop: &str) -> Value {
        let declared = |name: &str| {
            self.is_declared(id, name)
                .then(|| self.number(id, name))
                .flatten()
        };
        let [left, top, right, bottom] = self.content_inset(id);
        let padding = |side: &str, inset: f64| {
            declared(&format!("{side}Padding"))
                .or_else(|| declared("padding"))
                .unwrap_or(inset)
        };
        // The child a control names as its `background` or `contentItem`, or the object
        // it sets there.
        let slot = |name: &str| {
            if let Some(part) = self.bar_document(id, name) {
                let eval = Evaluator::with_measure(&part, None, self.measure);
                return Some(eval.implicit_size(part.root(), None));
            }
            let target = self.doc.file_binding(id, name)?.source.trim().to_string();
            let child = self.doc.find_by_name(&target)?.id;
            Some(self.implicit_size(child, None))
        };
        Value::Number(match prop {
            "padding" => declared("padding").unwrap_or(left),
            "leftPadding" => padding("left", left),
            "rightPadding" => padding("right", right),
            "topPadding" => padding("top", top),
            "bottomPadding" => padding("bottom", bottom),
            "horizontalPadding" => declared("padding").unwrap_or(left),
            "verticalPadding" => declared("padding").unwrap_or(top),
            "availableWidth" => {
                (self.axis(id, true).1 - padding("left", left) - padding("right", right)).max(0.)
            }
            "availableHeight" => {
                (self.axis(id, false).1 - padding("top", top) - padding("bottom", bottom)).max(0.)
            }
            "implicitBackgroundWidth" => slot("background").map_or(0., |s| s.x),
            "implicitBackgroundHeight" => slot("background").map_or(0., |s| s.y),
            "implicitContentWidth" => slot("contentItem").map_or(0., |s| s.x),
            "implicitContentHeight" => slot("contentItem").map_or(0., |s| s.y),
            "contentWidth" => self.implicit_size(id, None).x,
            "contentHeight" => self.implicit_size(id, None).y,
            "hovered" | "pressed" | "down" | "checked" | "highlighted" | "flat"
            | "visualFocus" | "activeFocus" | "focus" | "checkable" | "mirrored" => {
                return Value::Bool(false)
            }
            "enabled" | "hoverEnabled" | "antialiasing" | "smooth" => return Value::Bool(true),
            _ => 0.,
        })
    }

    pub fn number(&self, id: ItemId, prop: &str) -> Option<f64> {
        self.value(id, prop).as_number()
    }

    /// Whether `prop` is given a value in the file, the current state or an override,
    /// rather than left at its default.
    pub fn is_given(&self, id: ItemId, prop: &str) -> bool {
        let key = (id, prop.to_string());
        self.overrides.contains_key(&key)
            || self
                .doc
                .item(id)
                .is_some_and(|item| item.props.contains_key(prop))
            || self.doc.state_chain(self.state).into_iter().any(|state| {
                self.doc
                    .state(state)
                    .is_some_and(|s| s.overrides.contains_key(&key))
            })
    }

    /// A Rectangle's border width as Qt draws it: there is no border until
    /// `border.width` or `border.color` is set, and then its width defaults to 1.
    pub fn border_width(&self, id: ItemId) -> f64 {
        if self.is_given(id, "border.width") {
            self.number(id, "border.width").unwrap_or(0.).max(0.)
        } else if self.is_given(id, "border.color") {
            1.
        } else {
            0.
        }
    }

    pub fn bool(&self, id: ItemId, prop: &str) -> Option<bool> {
        let value = self.value(id, prop);
        (!value.is_undefined()).then(|| value.truthy())
    }

    pub fn text(&self, id: ItemId, prop: &str) -> Option<String> {
        self.value(id, prop).as_text()
    }

    pub fn color(&self, id: ItemId, prop: &str) -> Option<Rgba> {
        self.value(id, prop).to_color()
    }

    /// An enum property's value name, such as `AlignHCenter`.
    pub fn enum_name(&self, id: ItemId, prop: &str) -> Option<String> {
        match self.value(id, prop) {
            Value::Enum(name) | Value::String(name) => Some(name),
            _ => None,
        }
    }

    /// Whether the item and all its ancestors are visible.
    pub fn visible(&self, id: ItemId) -> bool {
        self.raw(id, "visible").truthy() || self.raw(id, "visible").is_undefined()
    }

    /// `id`'s children in paint order: by `z`, then document order.
    pub fn paint_order(&self, id: ItemId) -> Vec<ItemId> {
        let Some(item) = self.doc.item(id) else {
            return Vec::new();
        };
        // A Flipable shows its first visual child, or turned around, its second; a stack
        // shows its current one.
        let flip_side = match item.type_name.as_str() {
            "FlipableItem" => Some(usize::from(crate::studio_shapes::shows_back(
                self.raw(id, "flipAngle").as_number().unwrap_or(0.),
            ))),
            "StackLayout" | "SwipeView" => Some(
                self.raw(id, "currentIndex")
                    .as_number()
                    .unwrap_or(0.)
                    .max(0.) as usize,
            ),
            _ => None,
        };
        let mut children: Vec<(f64, ItemId)> = item
            .children
            .iter()
            .filter(|child| self.doc.type_info(**child).is_none_or(|info| info.visual))
            .enumerate()
            .filter(|(index, _)| flip_side.is_none_or(|side| *index == side))
            .map(|(_, child)| child)
            .map(|child| (self.raw(*child, "z").as_number().unwrap_or(0.), *child))
            .collect();
        children.sort_by(|a, b| a.0.total_cmp(&b.0));
        children.into_iter().map(|(_, id)| id).collect()
    }

    /// What a logic helper computes for `prop`, if `id` is one and `prop` is an output.
    fn logic_output(&self, id: ItemId, prop: &str) -> Option<Value> {
        let item = self.doc.item(id)?;
        if !crate::logic_helper::is_output(&item.type_name, prop) {
            return None;
        }
        let flag = |name| self.raw(id, name).truthy();
        let num = |name| self.raw(id, name).to_number();
        Some(match (item.type_name.as_str(), prop) {
            ("AndOperator", _) => Value::Bool(flag("input01") && flag("input02")),
            ("OrOperator", _) => Value::Bool(flag("input01") || flag("input02")),
            ("NotOperator", _) => Value::Bool(!flag("input")),
            ("MinMaxMapper", _) => {
                let (input, min, max) = (num("input"), num("minimum"), num("maximum"));
                let (above, below) = (input > max, input < min);
                match prop {
                    "output" => Value::Number(if above {
                        max
                    } else if below {
                        min
                    } else {
                        input
                    }),
                    "aboveMaximum" => Value::Bool(above),
                    "belowMinimum" => Value::Bool(below),
                    _ => Value::Bool(above || below),
                }
            }
            ("RangeMapper", _) => {
                let (in_min, in_max) = (num("inputMinimum"), num("inputMaximum"));
                let (out_min, out_max) = (num("outputMinimum"), num("outputMaximum"));
                let span = in_max - in_min;
                Value::Number(if span == 0. {
                    out_min
                } else {
                    (num("input") - in_min) / span * (out_max - out_min) + out_min
                })
            }
            ("StringMapper", _) => {
                let decimals = num("decimals").clamp(0., 20.) as usize;
                Value::String(format!("{:.*}", decimals, num("input")))
            }
            _ => return None,
        })
    }

    /// A Rectangle's gradient as `(horizontal, stops)`, stops sorted by position.
    pub fn gradient(&self, id: ItemId) -> Option<(bool, Vec<(f64, Rgba)>)> {
        let gradient = self.doc.file_gradient(id)?;
        let mut stops: Vec<(f64, Rgba)> = gradient
            .stops
            .iter()
            .filter_map(|stop| {
                let position = self.eval(id, &stop.position.source).as_number()?;
                let color = self.eval(id, &stop.color.source).to_color()?;
                Some((position.clamp(0., 1.), color))
            })
            .collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!stops.is_empty()).then_some((gradient.horizontal, stops))
    }

    /// An item's gradient geometry, evaluated in the item's scope, with its sorted stops.
    pub fn gradient_geometry(&self, id: ItemId) -> Option<(GradientGeometry, Vec<(f64, Rgba)>)> {
        let (horizontal, stops) = self.gradient(id)?;
        let gradient = self.doc.file_gradient(id)?;
        let n = |e: &Expr| self.eval(id, &e.source).as_number().unwrap_or(0.);
        let geometry = match &gradient.kind {
            GradientKind::Plain => GradientGeometry::Plain { horizontal },
            GradientKind::Linear { x1, y1, x2, y2 } => GradientGeometry::Linear {
                from: (n(x1), n(y1)),
                to: (n(x2), n(y2)),
            },
            GradientKind::Radial {
                center_x,
                center_y,
                center_radius,
            } => GradientGeometry::Radial {
                center: (n(center_x), n(center_y)),
                radius: n(center_radius),
            },
            GradientKind::Conical {
                center_x,
                center_y,
                angle,
            } => GradientGeometry::Conical {
                center: (n(center_x), n(center_y)),
                angle: n(angle),
            },
        };
        Some((geometry, stops))
    }

    /// Evaluates binding source text in the scope of item `id`.
    pub fn eval(&self, id: ItemId, source: &str) -> Value {
        match expr::parse(source) {
            Some(ast) => self.eval_ast(id, &ast),
            None => Value::Undefined,
        }
    }

    /// The names in binding `source` that nothing in scope defines, as QML would report
    /// with a ReferenceError. Text that is not a simple expression, such as a block, is
    /// not checked.
    pub fn unresolved_names(&self, id: ItemId, source: &str) -> Vec<String> {
        let Some(ast) = expr::parse(source) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        collect_roots(&ast, &mut names);
        let mut missing: Vec<String> = names
            .into_iter()
            .filter(|name| !self.resolves(id, name))
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    /// Whether a bare `name` read in the scope of `id` means something.
    fn resolves(&self, id: ItemId, name: &str) -> bool {
        const BUILTINS: &[&str] = &[
            "parent",
            "model",
            "index",
            "modelData",
            "this",
            "arguments",
            "console",
            "palette",
            "qsTr",
            "qsTrId",
            "qsTranslate",
            "parseInt",
            "parseFloat",
            "isNaN",
            "isFinite",
            "NaN",
            "Infinity",
            "undefined",
            "null",
            "true",
            "false",
        ];
        BUILTINS.contains(&name)
            || name.starts_with(|c: char| c.is_ascii_uppercase())
            || self.names.contains_key(name)
            || self.has_prop(id, name)
            || self.has_group(id, name)
            || self.doc.custom_property(id, name).is_some()
            || self.has_prop(self.doc.root(), name)
            || self.doc.custom_property(self.doc.root(), name).is_some()
            || self.doc.global(name).is_some()
            || self.doc.has_global_prefix(name)
            || self.doc.script_imports().iter().any(|(_, q)| q == name)
            || self
                .kept
                .get_or_init(|| self.doc.kept_names())
                .contains(name)
    }

    /// Whether `name` is something `item.name` can read.
    fn has_prop(&self, id: ItemId, name: &str) -> bool {
        matches!(
            name,
            "x" | "y" | "width" | "height" | "implicitWidth" | "implicitHeight"
        ) || is_builtin_prop(name)
            || self
            .doc
            .type_info(id)
            .is_some_and(|info| info.prop(name).is_some())
            || self.doc.file_binding(id, name).is_some()
            // A value laid over the document, such as a MouseArea's `containsMouse` while
            // a design runs.
            || self.overrides.contains_key(&(id, name.to_string()))
            // A declared property without a value, such as `required property string title`.
            || self.doc.custom_property(id, name).is_some()
            || self
                .doc
                .item(id)
                .is_some_and(|item| crate::logic_helper::is_output(&item.type_name, name))
    }

    fn has_group(&self, id: ItemId, name: &str) -> bool {
        let prefix = format!("{name}.");
        self.doc
            .type_info(id)
            .is_some_and(|info| info.props.iter().any(|p| p.name.starts_with(&prefix)))
            || self.doc.has_file_bindings(id, &prefix)
    }

    fn member(&self, object: Value, name: &str) -> Value {
        match object {
            Value::Item(target) => {
                if let Some(line) = AnchorLine::from_name(name) {
                    return Value::Anchor(target, line);
                }
                if self.has_prop(target, name) {
                    self.value(target, name)
                } else if self.has_group(target, name) {
                    Value::Group(target, name.to_string())
                } else if name == "parent" {
                    self.parent_of(target)
                } else if name == "palette" {
                    Value::Namespace("palette".into())
                } else {
                    Value::Undefined
                }
            }
            Value::Group(target, group) => self.value(target, &format!("{group}.{name}")),
            Value::Namespace(ns)
                if self.doc.global(&format!("{ns}.{name}")).is_some()
                    || self.doc.has_global_prefix(&format!("{ns}.{name}")) =>
            {
                let path = format!("{ns}.{name}");
                match self.doc.global(&path) {
                    Some(value) => Value::from_prop(value),
                    None => Value::Namespace(path),
                }
            }
            Value::Namespace(ns) => match (ns.as_str(), name) {
                ("Math", "PI") => Value::Number(std::f64::consts::PI),
                ("Math", "E") => Value::Number(std::f64::consts::E),
                ("Math", _) => Value::Undefined,
                ("palette", role) => palette_color(role).map_or(Value::Undefined, Value::Color),
                _ => Value::Enum(name.to_string()),
            },
            Value::String(s) if name == "length" => Value::Number(s.chars().count() as f64),
            Value::Array(items) if name == "length" => Value::Number(items.len() as f64),
            Value::Color(c) => match name {
                "r" => Value::Number(c.r.into()),
                "g" => Value::Number(c.g.into()),
                "b" => Value::Number(c.b.into()),
                "a" => Value::Number(c.a.into()),
                _ => Value::Undefined,
            },
            _ => Value::Undefined,
        }
    }

    /// An item's parent. The root's is the stand-in a placeholder context gives, if any.
    fn parent_of(&self, id: ItemId) -> Value {
        match self.doc.item(id).and_then(|item| item.parent) {
            Some(parent) => Value::Item(parent),
            None if self.doc.has_global_prefix("parent") => Value::Namespace("parent".into()),
            None => Value::Null,
        }
    }

    fn ident(&self, id: ItemId, name: &str) -> Value {
        if name == "parent" {
            return self.parent_of(id);
        }
        if let Some(item) = self.names.get(name) {
            return Value::Item(*item);
        }
        if self.has_prop(id, name) {
            return self.value(id, name);
        }
        if self.has_group(id, name) {
            return Value::Group(id, name.to_string());
        }
        // Properties of the file's root object are in scope everywhere.
        let root = self.doc.root();
        if self.has_prop(root, name) {
            return self.value(root, name);
        }
        // Values from outside the file, such as a delegate's model roles.
        if let Some(value) = self.doc.global(name) {
            return Value::from_prop(value);
        }
        if self.doc.has_global_prefix(name) {
            return Value::Namespace(name.to_string());
        }
        match name {
            "NaN" => Value::Number(f64::NAN),
            "Infinity" => Value::Number(f64::INFINITY),
            // Every item has a `palette`; unset, it is the Basic style's.
            "palette" => Value::Namespace("palette".into()),
            _ if name.starts_with(|c: char| c.is_ascii_uppercase()) => {
                Value::Namespace(name.to_string())
            }
            _ => Value::Undefined,
        }
    }

    fn eval_ast(&self, id: ItemId, ast: &Ast) -> Value {
        match ast {
            Ast::Number(n) => Value::Number(*n),
            Ast::String(s) => Value::String(s.clone()),
            Ast::Bool(b) => Value::Bool(*b),
            Ast::Null => Value::Null,
            Ast::Undefined => Value::Undefined,
            Ast::Ident(name) => self.ident(id, name),
            Ast::Member(object, name) => self.member(self.eval_ast(id, object), name),
            Ast::Index(object, index) => {
                let index = self.eval_ast(id, index).to_number();
                match self.eval_ast(id, object) {
                    Value::Array(items) if index >= 0. => items
                        .get(index as usize)
                        .cloned()
                        .unwrap_or(Value::Undefined),
                    Value::String(s) if index >= 0. => s
                        .chars()
                        .nth(index as usize)
                        .map_or(Value::Undefined, |c| Value::String(c.to_string())),
                    _ => Value::Undefined,
                }
            }
            Ast::Array(items) => {
                Value::Array(items.iter().map(|item| self.eval_ast(id, item)).collect())
            }
            Ast::Call(callee, args) => self.call(id, callee, args),
            Ast::Unary(op, operand) => {
                let value = self.eval_ast(id, operand);
                match *op {
                    "!" => Value::Bool(!value.truthy()),
                    "-" => Value::Number(-value.to_number()),
                    _ => Value::Number(value.to_number()),
                }
            }
            Ast::Binary(op, left, right) => {
                let left = self.eval_ast(id, left);
                match *op {
                    "&&" if !left.truthy() => return left,
                    "||" if left.truthy() => return left,
                    "??" if !matches!(left, Value::Undefined | Value::Null) => return left,
                    "&&" | "||" | "??" => return self.eval_ast(id, right),
                    _ => {}
                }
                binary(op, left, self.eval_ast(id, right))
            }
            Ast::Cond(condition, then, otherwise) => {
                if self.eval_ast(id, condition).truthy() {
                    self.eval_ast(id, then)
                } else {
                    self.eval_ast(id, otherwise)
                }
            }
        }
    }

    fn call(&self, id: ItemId, callee: &Ast, args: &[Ast]) -> Value {
        let args_v = || -> Vec<Value> { args.iter().map(|a| self.eval_ast(id, a)).collect() };
        match callee {
            Ast::Ident(name) => {
                let args = args_v();
                let arg = |ix: usize| args.get(ix).cloned().unwrap_or(Value::Undefined);
                match name.as_str() {
                    "qsTr" | "qsTrId" => {
                        // The previewed language's translation, when there is one.
                        let key = arg(0).to_text();
                        match self.doc.global(&format!("{TRANSLATION_PREFIX}{key}")) {
                            Some(PropValue::String(text)) => Value::String(text.clone()),
                            _ => Value::String(key),
                        }
                    }
                    "QT_TR_NOOP" | "QT_TRID_NOOP" => Value::String(arg(0).to_text()),
                    "qsTranslate" | "QT_TRANSLATE_NOOP" => Value::String(arg(1).to_text()),
                    "String" => Value::String(arg(0).to_text()),
                    "Number" | "parseFloat" => Value::Number(arg(0).to_number()),
                    "parseInt" => Value::Number(arg(0).to_number().trunc()),
                    "Boolean" => Value::Bool(arg(0).truthy()),
                    "isNaN" => Value::Bool(arg(0).to_number().is_nan()),
                    _ => Value::Undefined,
                }
            }
            Ast::Member(object, method) => {
                if let Ast::Ident(ns) = object.as_ref() {
                    if !self.names.contains_key(ns.as_str()) {
                        match ns.as_str() {
                            "Math" => return math(method, &args_v()),
                            "Qt" => return qt(method, &args_v()),
                            _ => {}
                        }
                        // A function from an imported script: `import "logic.js" as Logic`.
                        if let Some((file, _)) = self
                            .doc
                            .script_imports()
                            .into_iter()
                            .find(|(_, qualifier)| qualifier == ns)
                        {
                            return self
                                .measure
                                .call_script(&file, method, &args_v())
                                .unwrap_or(Value::Undefined);
                        }
                    }
                }
                let object = self.eval_ast(id, object);
                method_call(object, method, &args_v())
            }
            _ => Value::Undefined,
        }
    }
}

fn binary(op: &str, left: Value, right: Value) -> Value {
    let stringy = |v: &Value| matches!(v, Value::String(_) | Value::Color(_) | Value::Array(_));
    match op {
        "+" if stringy(&left) || stringy(&right) => {
            Value::String(left.to_text() + &right.to_text())
        }
        "+" => Value::Number(left.to_number() + right.to_number()),
        "-" => Value::Number(left.to_number() - right.to_number()),
        "*" => Value::Number(left.to_number() * right.to_number()),
        "/" => Value::Number(left.to_number() / right.to_number()),
        "%" => Value::Number(left.to_number() % right.to_number()),
        "==" | "===" => Value::Bool(left.loose_eq(&right)),
        "!=" | "!==" => Value::Bool(!left.loose_eq(&right)),
        "<" | ">" | "<=" | ">=" => {
            let ordering = match (&left, &right) {
                (Value::String(a), Value::String(b)) => a.partial_cmp(b),
                _ => left.to_number().partial_cmp(&right.to_number()),
            };
            let Some(ordering) = ordering else {
                return Value::Bool(false);
            };
            Value::Bool(match op {
                "<" => ordering.is_lt(),
                ">" => ordering.is_gt(),
                "<=" => ordering.is_le(),
                _ => ordering.is_ge(),
            })
        }
        "|" => match (left, right) {
            (Value::Enum(a), Value::Enum(b)) => Value::Enum(format!("{a}|{b}")),
            (a, b) => Value::Number(((a.to_number() as i64) | (b.to_number() as i64)) as f64),
        },
        "&" => Value::Number(((left.to_number() as i64) & (right.to_number() as i64)) as f64),
        _ => Value::Undefined,
    }
}

fn math(name: &str, args: &[Value]) -> Value {
    let n = |ix: usize| args.get(ix).map_or(f64::NAN, Value::to_number);
    Value::Number(match name {
        "abs" => n(0).abs(),
        "round" => (n(0) + 0.5).floor(),
        "floor" => n(0).floor(),
        "ceil" => n(0).ceil(),
        "sqrt" => n(0).sqrt(),
        "pow" => n(0).powf(n(1)),
        "sin" => n(0).sin(),
        "cos" => n(0).cos(),
        "min" => args
            .iter()
            .map(Value::to_number)
            .fold(f64::INFINITY, f64::min),
        "max" => args
            .iter()
            .map(Value::to_number)
            .fold(f64::NEG_INFINITY, f64::max),
        _ => return Value::Undefined,
    })
}

fn rgb_to_hsv(c: Rgba) -> (f32, f32, f32) {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let delta = max - min;
    let h = if delta == 0. {
        0.
    } else if max == c.r {
        ((c.g - c.b) / delta).rem_euclid(6.)
    } else if max == c.g {
        (c.b - c.r) / delta + 2.
    } else {
        (c.r - c.g) / delta + 4.
    } / 6.;
    let s = if max == 0. { 0. } else { delta / max };
    (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32, a: f32) -> Rgba {
    let h = h.rem_euclid(1.) * 6.;
    let c = v * s;
    let x = c * (1. - (h % 2. - 1.).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = v - c;
    Rgba {
        r: r + m,
        g: g + m,
        b: b + m,
        a,
    }
}

fn hsl_to_rgb(h: f32, s: f32, l: f32, a: f32) -> Rgba {
    let v = l + s * l.min(1. - l);
    let sv = if v == 0. { 0. } else { 2. * (1. - l / v) };
    hsv_to_rgb(h, sv, v, a)
}

/// Properties every Item or Control has that the type registry does not list, read by
/// templates and hand-written bindings. See [`Evaluator::builtin`].
fn is_builtin_prop(name: &str) -> bool {
    matches!(
        name,
        "padding"
            | "leftPadding"
            | "rightPadding"
            | "topPadding"
            | "bottomPadding"
            | "horizontalPadding"
            | "verticalPadding"
            | "inset"
            | "leftInset"
            | "rightInset"
            | "topInset"
            | "bottomInset"
            | "availableWidth"
            | "availableHeight"
            | "implicitBackgroundWidth"
            | "implicitBackgroundHeight"
            | "implicitContentWidth"
            | "implicitContentHeight"
            | "implicitIndicatorWidth"
            | "implicitIndicatorHeight"
            | "contentWidth"
            | "contentHeight"
            | "hovered"
            | "pressed"
            | "down"
            | "checked"
            | "checkable"
            | "highlighted"
            | "flat"
            | "visualFocus"
            | "activeFocus"
            | "focus"
            | "mirrored"
            | "enabled"
            | "hoverEnabled"
            | "antialiasing"
            | "smooth"
            | "baselineOffset"
            | "childrenRect"
    )
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

/// The size the canvas shows a root that has none of its own at.
pub const DEFAULT_ROOT_SIZE: Vec2 = Vec2 { x: 640., y: 480. };

/// A color role of Qt Quick Controls' Basic style palette.
fn palette_color(role: &str) -> Option<Rgba> {
    let rgb = match role {
        "window" | "base" | "brightText" | "toolTipBase" => 0xffffff,
        "windowText" | "buttonText" => 0x26282a,
        "text" | "dark" => 0x353637,
        "button" | "alternateBase" => 0xe0e0e0,
        "light" => 0xf6f6f6,
        "midlight" => 0xe4e4e4,
        "mid" => 0xbdbdbd,
        "shadow" => 0x28282a,
        "highlight" => 0x0066ff,
        "highlightedText" => 0x090909,
        "link" => 0x45a7d7,
        "linkVisited" => 0x7d5fae,
        "toolTipText" => 0x000000,
        "placeholderText" => 0x7f7f7f,
        "accent" => 0x0066ff,
        _ => return None,
    };
    Some(Rgba::rgb(rgb))
}

fn qt(name: &str, args: &[Value]) -> Value {
    let n =
        |ix: usize, default: f64| args.get(ix).and_then(Value::as_number).unwrap_or(default) as f32;
    let color = |ix: usize| args.get(ix).and_then(Value::to_color);
    match name {
        "rgba" => Value::Color(Rgba {
            r: n(0, 0.),
            g: n(1, 0.),
            b: n(2, 0.),
            a: n(3, 1.),
        }),
        "hsla" => Value::Color(hsl_to_rgb(n(0, 0.), n(1, 0.), n(2, 0.), n(3, 1.))),
        "hsva" => Value::Color(hsv_to_rgb(n(0, 0.), n(1, 0.), n(2, 0.), n(3, 1.))),
        "alpha" => color(0).map_or(Value::Undefined, |c| {
            Value::Color(Rgba { a: n(1, 1.), ..c })
        }),
        // Like QColor::lighter and darker, which scale the HSV value.
        "lighter" | "darker" => color(0).map_or(Value::Undefined, |c| {
            let factor = n(1, if name == "lighter" { 1.5 } else { 2. });
            let (h, mut s, mut v) = rgb_to_hsv(c);
            if name == "lighter" {
                v *= factor;
                if v > 1. {
                    s = (s - (v - 1.)).max(0.);
                    v = 1.;
                }
            } else if factor > 0. {
                v /= factor;
            }
            Value::Color(hsv_to_rgb(h, s, v, c.a))
        }),
        "tint" => match (color(0), color(1)) {
            (Some(base), Some(tint)) => {
                let mix = |b: f32, t: f32| b * (1. - tint.a) + t * tint.a;
                Value::Color(Rgba {
                    r: mix(base.r, tint.r),
                    g: mix(base.g, tint.g),
                    b: mix(base.b, tint.b),
                    a: base.a,
                })
            }
            _ => Value::Undefined,
        },
        "color" => args
            .first()
            .and_then(Value::to_color)
            .map_or(Value::Undefined, Value::Color),
        _ => Value::Undefined,
    }
}

/// `"%1 of %2".arg(a)` replaces the lowest-numbered marker, like QString::arg.
fn string_arg(text: &str, value: &str) -> String {
    let markers = || {
        text.match_indices('%').filter_map(|(ix, _)| {
            let digits: String = text[ix + 1..]
                .chars()
                .take(2)
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<u32>().ok().map(|n| (ix, digits.len(), n))
        })
    };
    let Some(lowest) = markers().map(|(_, _, n)| n).min() else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (ix, len, n) in markers() {
        if n == lowest {
            out.push_str(&text[last..ix]);
            out.push_str(value);
            last = ix + 1 + len;
        }
    }
    out.push_str(&text[last..]);
    out
}

fn method_call(object: Value, method: &str, args: &[Value]) -> Value {
    let arg = |ix: usize| args.get(ix).cloned().unwrap_or(Value::Undefined);
    match (&object, method) {
        (Value::String(s), "arg") => Value::String(string_arg(s, &arg(0).to_text())),
        (Value::String(s), "toUpperCase") => Value::String(s.to_uppercase()),
        (Value::String(s), "toLowerCase") => Value::String(s.to_lowercase()),
        (Value::String(s), "trim") => Value::String(s.trim().to_string()),
        (Value::Number(n), "toFixed") => {
            let digits = arg(0).as_number().unwrap_or(0.).clamp(0., 20.) as usize;
            Value::String(format!("{n:.digits$}"))
        }
        (_, "toString") => Value::String(object.to_text()),
        _ => Value::Undefined,
    }
}

/// The bare names an expression reads: plain identifiers and the start of each member
/// chain, but not the member names after a dot.
fn collect_roots(ast: &Ast, out: &mut Vec<String>) {
    match ast {
        Ast::Ident(name) => out.push(name.clone()),
        Ast::Member(object, _) => collect_roots(object, out),
        Ast::Index(object, index) => {
            collect_roots(object, out);
            collect_roots(index, out);
        }
        Ast::Call(callee, args) => {
            collect_roots(callee, out);
            args.iter().for_each(|a| collect_roots(a, out));
        }
        Ast::Array(items) => items.iter().for_each(|a| collect_roots(a, out)),
        Ast::Unary(_, a) => collect_roots(a, out),
        Ast::Binary(_, a, b) => {
            collect_roots(a, out);
            collect_roots(b, out);
        }
        Ast::Cond(a, b, c) => {
            collect_roots(a, out);
            collect_roots(b, out);
            collect_roots(c, out);
        }
        Ast::Number(_) | Ast::String(_) | Ast::Bool(_) | Ast::Null | Ast::Undefined => {}
    }
}

/// `value` as a property value of `kind`, such as what an instance passes to its
/// component. `None` when it does not fit.
pub fn to_prop_value(kind: crate::PropKind, value: Value) -> Option<crate::PropValue> {
    use crate::{PropKind as K, PropValue as P};
    use Value as V;
    Some(match (kind, value) {
        (K::Number, V::Number(n)) => P::Number(n),
        (K::Int, V::Number(n)) => P::Int(n as i64),
        (K::Bool, V::Bool(b)) => P::Bool(b),
        (K::String, value) if !value.is_undefined() => P::String(value.to_text()),
        (K::Url, value) if !value.is_undefined() => P::Url(value.to_text()),
        (K::Color, value) => P::Color(value.to_color()?),
        (K::Enum(_), V::Enum(name)) => P::Enum(name),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_arg_replaces_lowest_marker() {
        assert_eq!(string_arg("%2 of %1", "a"), "%2 of a");
        assert_eq!(string_arg("%1 and %1", "x"), "x and x");
        assert_eq!(string_arg("none", "x"), "none");
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("red"), Some(Rgba::rgb(0xff0000)));
        assert_eq!(parse_color("SteelBlue"), Some(Rgba::rgb(0x4682b4)));
        assert_eq!(parse_color("#f00"), Some(Rgba::rgb(0xff0000)));
        assert_eq!(parse_color("transparent").map(|c| c.a), Some(0.));
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn numbers_format_like_javascript() {
        assert_eq!(js_number(3.), "3");
        assert_eq!(js_number(0.5), "0.5");
        assert_eq!(js_number(-0.), "0");
    }
}
