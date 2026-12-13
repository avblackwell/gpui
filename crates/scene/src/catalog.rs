//! The Components library: the built-in QML types a designer can add, grouped like Qt
//! Design Studio's Components view, with the values each starts with.

use std::sync::OnceLock;

use crate::{Item, ItemId, Op, PropValue, Rgba, SceneDocument, Subtree};

/// One entry of the library.
#[derive(Clone, Debug)]
pub struct Component {
    /// The QML type, a key into the [`TypeRegistry`](crate::TypeRegistry).
    pub type_name: &'static str,
    /// The name shown in the library, such as "Mouse Area".
    pub label: &'static str,
    /// The library group, one of [`GROUPS`].
    pub group: &'static str,
    /// What a new instance starts with, besides its position.
    pub initial: Vec<(&'static str, PropValue)>,
}

/// The library groups, in display order.
pub const GROUPS: &[&str] = &[
    "Basic",
    "Positioner",
    "Layout",
    "Controls",
    "Containers",
    "Views",
    "Instancers",
    "Studio Components",
    "Logic Helpers",
    "Animation",
];

impl Component {
    /// A new detached item of this component at `(x, y)` in its parent, named uniquely
    /// for `doc`.
    pub fn instantiate(&self, doc: &SceneDocument, x: f64, y: f64) -> Item {
        let mut item = Item::new(self.type_name, doc.unique_name(self.type_name));
        // A non-visual object has no position.
        if doc
            .types()
            .get(self.type_name)
            .is_none_or(|info| info.visual)
        {
            item = item
                .with_prop("x", PropValue::Number(x.round()))
                .with_prop("y", PropValue::Number(y.round()));
        }
        for (prop, value) in &self.initial {
            item = item.with_prop(*prop, value.clone());
        }
        item
    }

    /// The ops that add a new instance at `(x, y)` inside `parent` at `index`: the import
    /// of the type's module if the document lacks it, then the item. Apply them in one
    /// transaction so adding is one undo step. Returns the new item's id.
    pub fn insert_ops(
        &self,
        doc: &SceneDocument,
        parent: ItemId,
        index: usize,
        x: f64,
        y: f64,
    ) -> (ItemId, Vec<Op>) {
        let mut ops = Vec::new();
        if let Some(info) = doc.types().get(self.type_name) {
            if !info.module.is_empty() && !doc.has_import(info.module) {
                ops.push(Op::AddImport {
                    module: info.module.to_string(),
                });
            }
        }
        let item = self.instantiate(doc, x, y);
        let id = item.id;
        ops.push(Op::InsertItem {
            subtree: Subtree::single(item),
            parent,
            index,
        });
        // Views start with a sample model and a delegate that shows it, as in Qt Design
        // Studio.
        if let Some((delegate, extra)) = view_template(self.type_name) {
            ops.push(Op::SetListElements {
                id,
                elements: Some(sample_elements()),
            });
            ops.push(Op::SetDelegate {
                id,
                source: Some(delegate.to_string()),
            });
            for (name, value) in extra {
                ops.push(Op::SetFileBinding {
                    id,
                    name: name.to_string(),
                    value: Some(value.to_string()),
                });
            }
        }
        if self.type_name == crate::list_model::LIST_MODEL {
            ops.push(Op::SetListElements {
                id,
                elements: Some(sample_elements()),
            });
        }
        (id, ops)
    }

    /// The starting size, for placing the item centered on a drop point.
    pub fn size(&self) -> (f64, f64) {
        let get = |name| {
            self.initial
                .iter()
                .find(|(prop, _)| *prop == name)
                .and_then(|(_, value)| match value {
                    PropValue::Number(n) => Some(*n),
                    _ => None,
                })
                .unwrap_or(100.)
        };
        (get("width"), get("height"))
    }

    /// Whether the component matches a search: every word of `query` appears in its label
    /// or type name, ignoring case and spaces, so "mousearea" and "mouse" find Mouse Area.
    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!(
            "{} {} {}",
            self.label,
            self.type_name,
            self.label.replace(' ', "")
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|word| haystack.contains(&word.to_lowercase()))
    }
}

/// Four elements with a `name` and a `colorCode`, the model new views start with.
fn sample_elements() -> Vec<crate::list_model::ListElement> {
    [
        ("Grey", "grey"),
        ("Red", "red"),
        ("Blue", "blue"),
        ("Green", "green"),
    ]
    .into_iter()
    .map(|(name, color)| {
        vec![
            ("name".to_string(), format!("\"{name}\"")),
            ("colorCode".to_string(), format!("\"{color}\"")),
        ]
    })
    .collect()
}

/// A new view's delegate source and any bindings kept as text that it needs.
fn view_template(type_name: &str) -> Option<(&'static str, Vec<(&'static str, &'static str)>)> {
    const LIST: &str = "Item {\n    x: 5\n    width: 80\n    height: 40\n\n    Row {\n        spacing: 10\n\n        Rectangle {\n            width: 40\n            height: 40\n            color: colorCode\n        }\n\n        Text {\n            text: name\n            anchors.verticalCenter: parent.verticalCenter\n            font.bold: true\n        }\n    }\n}";
    const CELL: &str = "Item {\n    width: 70\n    height: 70\n\n    Column {\n        spacing: 5\n        anchors.horizontalCenter: parent.horizontalCenter\n\n        Rectangle {\n            width: 40\n            height: 40\n            color: colorCode\n            anchors.horizontalCenter: parent.horizontalCenter\n        }\n\n        Text {\n            text: name\n            font.bold: true\n            anchors.horizontalCenter: parent.horizontalCenter\n        }\n    }\n}";
    match type_name {
        "ListView" => Some((LIST, vec![])),
        "GridView" => Some((CELL, vec![])),
        "PathView" => Some((
            CELL,
            vec![(
                "path",
                "Path {\n    startX: 120\n    startY: 100\n    PathQuad { x: 120; y: 25; controlX: 260; controlY: 75 }\n    PathQuad { x: 120; y: 100; controlX: -20; controlY: 75 }\n}",
            )],
        )),
        _ => None,
    }
}

/// Where an item dropped onto `target` goes: inside it, last, if it is the root or a
/// container (see [`TypeInfo::container`](crate::TypeInfo::container)); otherwise right
/// after it in its parent. `None` if `target` is not in the document.
pub fn drop_target(doc: &SceneDocument, target: ItemId) -> Option<(ItemId, usize)> {
    let item = doc.item(target)?;
    let container = doc.type_info(target).is_some_and(|info| info.container);
    match item.parent {
        Some(parent) if !container => Some((parent, doc.index_in_parent(target)? + 1)),
        _ => Some((target, item.children.len())),
    }
}

/// Every component, grouped by [`GROUPS`] order.
pub fn components() -> &'static [Component] {
    static CATALOG: OnceLock<Vec<Component>> = OnceLock::new();
    CATALOG.get_or_init(build)
}

/// The library entry for one of `doc`'s project components, listed under "My
/// Components". Instances start with the component's own values.
pub fn project_component(doc: &SceneDocument, type_name: &str) -> Option<Component> {
    let info = doc.types().get(type_name)?;
    crate::components::is_component(info).then(|| Component {
        type_name: info.name,
        label: info.name,
        group: crate::components::GROUP,
        initial: Vec::new(),
    })
}

/// Looks a component up by type name.
pub fn component(type_name: &str) -> Option<&'static Component> {
    components().iter().find(|c| c.type_name == type_name)
}

/// The components matching `query`, in library order. An empty query matches all.
pub fn search(query: &str) -> Vec<&'static Component> {
    components().iter().filter(|c| c.matches(query)).collect()
}

fn build() -> Vec<Component> {
    use PropValue as V;
    let size = |w: f64, h: f64| vec![("width", V::Number(w)), ("height", V::Number(h))];
    let with = |mut base: Vec<(&'static str, PropValue)>, extra: Vec<(&'static str, PropValue)>| {
        base.extend(extra);
        base
    };
    let text = |s: &str| V::String(s.into());
    let entry = |group, type_name, label, initial| Component {
        type_name,
        label,
        group,
        initial,
    };

    let mut all = vec![
        // Basic.
        entry("Basic", "Item", "Item", size(200., 200.)),
        entry(
            "Basic",
            "Rectangle",
            "Rectangle",
            with(
                size(200., 200.),
                vec![("color", V::Color(Rgba::rgb(0xffffff)))],
            ),
        ),
        // Text sizes itself to its content.
        entry(
            "Basic",
            "Text",
            "Text",
            vec![("text", text("Text")), ("font.pixelSize", V::Int(12))],
        ),
        entry(
            "Basic",
            "TextEdit",
            "Text Edit",
            with(
                size(80., 20.),
                vec![("text", text("Text Edit")), ("font.pixelSize", V::Int(12))],
            ),
        ),
        entry(
            "Basic",
            "TextInput",
            "Text Input",
            with(
                size(80., 20.),
                vec![("text", text("Text Input")), ("font.pixelSize", V::Int(12))],
            ),
        ),
        entry("Basic", "Image", "Image", size(100., 100.)),
        entry("Basic", "BorderImage", "Border Image", size(100., 100.)),
        entry("Basic", "AnimatedImage", "Animated Image", size(100., 100.)),
        entry("Basic", "MouseArea", "Mouse Area", size(100., 100.)),
        entry("Basic", "FocusScope", "Focus Scope", size(100., 100.)),
        entry("Basic", "Flickable", "Flickable", size(300., 300.)),
        // Positioner.
        entry("Positioner", "Row", "Row", size(200., 50.)),
        entry("Positioner", "Column", "Column", size(50., 200.)),
        entry("Positioner", "Grid", "Grid", size(200., 200.)),
        entry("Positioner", "Flow", "Flow", size(200., 200.)),
        // Layout.
        entry("Layout", "RowLayout", "Row Layout", size(200., 50.)),
        entry("Layout", "ColumnLayout", "Column Layout", size(50., 200.)),
        entry("Layout", "GridLayout", "Grid Layout", size(200., 200.)),
        entry("Layout", "StackLayout", "Stack Layout", size(200., 200.)),
    ];

    let control = |type_name, label, w: f64, h: f64, extra: Vec<(&'static str, PropValue)>| {
        entry("Controls", type_name, label, with(size(w, h), extra))
    };
    let labelled = |s: &str| vec![("text", text(s))];
    all.extend([
        control("Button", "Button", 100., 40., labelled("Button")),
        control("CheckBox", "Check Box", 120., 40., labelled("Check Box")),
        control(
            "RadioButton",
            "Radio Button",
            130.,
            40.,
            labelled("Radio Button"),
        ),
        control("Switch", "Switch", 110., 40., labelled("Switch")),
        control(
            "DelayButton",
            "Delay Button",
            120.,
            40.,
            labelled("Delay Button"),
        ),
        control("RoundButton", "Round Button", 40., 40., labelled("+")),
        control(
            "ToolButton",
            "Tool Button",
            100.,
            40.,
            labelled("Tool Button"),
        ),
        control("TabButton", "Tab Button", 100., 40., labelled("Tab Button")),
        control("Label", "Label", 80., 20., labelled("Label")),
        control(
            "TextField",
            "Text Field",
            200.,
            40.,
            vec![("placeholderText", text("Text Field"))],
        ),
        control(
            "TextArea",
            "Text Area",
            200.,
            100.,
            vec![("placeholderText", text("Text Area"))],
        ),
        control("Slider", "Slider", 200., 40., vec![]),
        control("RangeSlider", "Range Slider", 200., 40., vec![]),
        control("Dial", "Dial", 100., 100., vec![]),
        control("SpinBox", "Spin Box", 140., 40., vec![]),
        control("ComboBox", "Combo Box", 140., 40., vec![]),
        control("Tumbler", "Tumbler", 60., 200., vec![]),
        control(
            "ProgressBar",
            "Progress Bar",
            200.,
            6.,
            vec![("value", V::Number(0.5))],
        ),
        control("BusyIndicator", "Busy Indicator", 60., 60., vec![]),
        control(
            "PageIndicator",
            "Page Indicator",
            60.,
            20.,
            vec![("count", V::Int(3))],
        ),
        control("TabBar", "Tab Bar", 240., 40., vec![]),
        control("ToolBar", "Tool Bar", 360., 40., vec![]),
        control("ToolSeparator", "Tool Separator", 10., 40., vec![]),
        control(
            "ItemDelegate",
            "Item Delegate",
            160.,
            40.,
            labelled("Item Delegate"),
        ),
        control(
            "CheckDelegate",
            "Check Delegate",
            160.,
            40.,
            labelled("Check Delegate"),
        ),
        control(
            "RadioDelegate",
            "Radio Delegate",
            160.,
            40.,
            labelled("Radio Delegate"),
        ),
        control(
            "SwitchDelegate",
            "Switch Delegate",
            160.,
            40.,
            labelled("Switch Delegate"),
        ),
        control(
            "SwipeDelegate",
            "Swipe Delegate",
            160.,
            40.,
            labelled("Swipe Delegate"),
        ),
    ]);

    let container = |type_name, label, extra: Vec<(&'static str, PropValue)>| {
        entry(
            "Containers",
            type_name,
            label,
            with(size(200., 200.), extra),
        )
    };
    all.extend([
        container("Frame", "Frame", vec![]),
        container("GroupBox", "Group Box", vec![("title", text("Group Box"))]),
        container("Pane", "Pane", vec![]),
        container("Page", "Page", vec![]),
        container("ScrollView", "Scroll View", vec![]),
        container("Control", "Control", vec![]),
        // Views.
        entry("Views", "ListView", "List View", size(160., 300.)),
        entry("Views", "GridView", "Grid View", size(300., 300.)),
        entry("Views", "PathView", "Path View", size(250., 250.)),
        entry("Views", "SwipeView", "Swipe View", size(200., 200.)),
        entry("Views", "StackView", "Stack View", size(200., 200.)),
        entry("Views", "ListModel", "List Model", vec![]),
        // Instancers.
        entry(
            "Instancers",
            "Repeater",
            "Repeater",
            vec![("model", V::Int(3))],
        ),
        entry("Instancers", "Loader", "Loader", size(200., 200.)),
    ]);
    all.extend(
        crate::studio_shapes::TYPES
            .iter()
            .map(|(type_name, label)| {
                entry(
                    "Studio Components",
                    type_name,
                    label,
                    crate::studio_shapes::initial(type_name),
                )
            }),
    );
    all.extend(
        crate::logic_helper::TYPES
            .iter()
            .map(|(type_name, label)| entry("Logic Helpers", type_name, label, vec![])),
    );
    all.extend(crate::animation::TYPES.iter().map(|(type_name, label)| {
        let initial = match *type_name {
            "SequentialAnimation" | "ParallelAnimation" | "ScriptAction" => vec![],
            "PropertyAction" => vec![("property", V::String("opacity".into()))],
            "PauseAnimation" => vec![("duration", V::Int(250))],
            "ColorAnimation" => vec![
                ("property", V::String("color".into())),
                ("duration", V::Int(250)),
            ],
            "RotationAnimation" => vec![
                ("property", V::String("rotation".into())),
                ("to", V::Number(360.)),
                ("duration", V::Int(1000)),
            ],
            _ => vec![
                ("property", V::String("x".into())),
                ("duration", V::Int(250)),
            ],
        };
        entry("Animation", type_name, label, initial)
    }));
    // Group order, keeping each group's own order.
    all.sort_by_key(|c| GROUPS.iter().position(|g| *g == c.group));
    all
}
