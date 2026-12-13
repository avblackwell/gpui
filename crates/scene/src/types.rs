//! Item types as data. The property editor is generated from these descriptions, so a new
//! type needs no panel code.

use crate::value::{PropKind, PropValue, Rgba};

/// One property of a type: its kind, default and editor hints.
#[derive(Clone, Debug)]
pub struct PropSpec {
    pub name: &'static str,
    /// Label shown in the property editor.
    pub label: &'static str,
    /// Section of the property editor the property is listed under.
    pub group: &'static str,
    pub kind: PropKind,
    pub default: PropValue,
}

#[derive(Clone, Debug)]
pub struct TypeInfo {
    pub name: &'static str,
    /// The QML module that provides the type, such as `QtQuick.Controls`.
    pub module: &'static str,
    /// Whether the type is meant to hold child items, like `Rectangle` or `Row`. Items
    /// dropped onto a container go inside it; dropped onto anything else, they go next
    /// to it.
    pub container: bool,
    /// Whether instances are drawn and placed. Non-visual types, such as the logic
    /// helpers, have no geometry: the canvas skips them and Navigator still lists them.
    pub visual: bool,
    /// Inherited properties first, then the type's own.
    pub props: Vec<PropSpec>,
}

impl TypeInfo {
    pub fn prop(&self, name: &str) -> Option<&PropSpec> {
        self.props.iter().find(|spec| spec.name == name)
    }

    /// Property groups in the order they first appear.
    pub fn groups(&self) -> Vec<&'static str> {
        let mut groups = Vec::new();
        for spec in &self.props {
            if !groups.contains(&spec.group) {
                groups.push(spec.group);
            }
        }
        groups
    }
}

#[derive(Clone, Debug, Default)]
pub struct TypeRegistry {
    types: Vec<TypeInfo>,
    /// Project components whose root draws nothing, such as a file whose root is a
    /// `QtObject`: kept as code where they are used, without a warning.
    non_visual: Vec<String>,
    /// Each project component's file text, to size an instance by the values it passes.
    sources: Vec<(String, std::sync::Arc<str>)>,
}

impl TypeRegistry {
    pub fn get(&self, name: &str) -> Option<&TypeInfo> {
        self.types.iter().find(|info| info.name == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &TypeInfo> {
        self.types.iter()
    }

    /// Records the file text component `name` was read from.
    pub fn set_source(&mut self, name: &str, text: &str) {
        self.sources.retain(|(n, _)| n != name);
        self.sources.push((name.to_string(), text.into()));
    }

    /// The file text component `name` was read from, if it is a project file.
    pub fn source(&self, name: &str) -> Option<&str> {
        self.sources
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, text)| &**text)
    }

    /// Records that component `name` draws nothing.
    pub fn mark_non_visual(&mut self, name: &str) {
        if !self.is_non_visual(name) {
            self.non_visual.push(name.to_string());
        }
    }

    /// Whether `name` is a project component that draws nothing.
    pub fn is_non_visual(&self, name: &str) -> bool {
        self.non_visual.iter().any(|n| n == name)
    }

    pub fn register(&mut self, info: TypeInfo) {
        self.types.retain(|existing| existing.name != info.name);
        self.types.push(info);
    }

    /// The built-in QtQuick-like types.
    pub fn builtin() -> Self {
        fn spec(
            group: &'static str,
            name: &'static str,
            label: &'static str,
            kind: PropKind,
            default: PropValue,
        ) -> PropSpec {
            PropSpec {
                name,
                label,
                group,
                kind,
                default,
            }
        }
        use PropKind as K;
        use PropValue as V;

        // Every visual type inherits Item's properties, like QtQuick. Width and height
        // default to 0 as in Qt; items that have content (Text, positioners, layouts)
        // size themselves when they are not set.
        let item_props = || {
            vec![
                spec("Geometry - 2D", "x", "X", K::Number, V::Number(0.)),
                spec("Geometry - 2D", "y", "Y", K::Number, V::Number(0.)),
                spec("Geometry - 2D", "width", "Width", K::Number, V::Number(0.)),
                spec(
                    "Geometry - 2D",
                    "height",
                    "Height",
                    K::Number,
                    V::Number(0.),
                ),
                spec("Geometry - 2D", "z", "Z", K::Number, V::Number(0.)),
                spec(
                    "Geometry - 2D",
                    "rotation",
                    "Rotation",
                    K::Number,
                    V::Number(0.),
                ),
                spec("Visibility", "visible", "Visible", K::Bool, V::Bool(true)),
                spec("Visibility", "opacity", "Opacity", K::Number, V::Number(1.)),
                spec("Visibility", "clip", "Clip", K::Bool, V::Bool(false)),
            ]
        };
        let ty_in =
            |module: &'static str, container: bool, name: &'static str, own: Vec<PropSpec>| {
                let mut props = item_props();
                props.extend(own);
                TypeInfo {
                    name,
                    module,
                    container,
                    visual: true,
                    props,
                }
            };
        let ty = |name: &'static str, own: Vec<PropSpec>| {
            let container = matches!(name, "Item" | "Rectangle" | "Row" | "Column");
            let module = match name {
                "TextField" | "Button" => CONTROLS,
                _ => QUICK,
            };
            ty_in(module, container, name, own)
        };
        const H_ALIGN: &[&str] = &["AlignLeft", "AlignHCenter", "AlignRight", "AlignJustify"];
        const V_ALIGN: &[&str] = &["AlignTop", "AlignVCenter", "AlignBottom"];
        const WRAP_MODE: &[&str] = &["NoWrap", "WordWrap", "WrapAnywhere", "Wrap"];
        const ELIDE: &[&str] = &["ElideNone", "ElideLeft", "ElideMiddle", "ElideRight"];
        const TEXT_FORMAT: &[&str] = &[
            "AutoText",
            "PlainText",
            "RichText",
            "StyledText",
            "MarkdownText",
        ];
        const FONT_WEIGHT: &[&str] = &[
            "Font.Thin",
            "Font.ExtraLight",
            "Font.Light",
            "Font.Normal",
            "Font.Medium",
            "Font.DemiBold",
            "Font.Bold",
            "Font.ExtraBold",
            "Font.Black",
        ];
        const ECHO_MODE: &[&str] = &["Normal", "Password", "NoEcho", "PasswordEchoOnEdit"];
        const FILL_MODE: &[&str] = &[
            "Stretch",
            "PreserveAspectFit",
            "PreserveAspectCrop",
            "Tile",
            "TileVertically",
            "TileHorizontally",
            "Pad",
        ];
        const IMAGE_H_ALIGN: &[&str] = &["AlignLeft", "AlignHCenter", "AlignRight"];
        const TILE_MODE: &[&str] = &["Stretch", "Repeat", "Round"];
        let black = V::Color(Rgba::rgb(0x000000));

        let mut registry = Self::default();
        registry.register(ty("Item", vec![]));
        // A window as the root of a file, such as a project's `App.qml`: its content is
        // drawn on its `color`, at its size.
        let window_props = || {
            vec![
                spec(
                    "Window",
                    "color",
                    "Color",
                    K::Color,
                    V::Color(Rgba::rgb(0xffffff)),
                ),
                spec(
                    "Window",
                    "title",
                    "Title",
                    K::String,
                    V::String(String::new()),
                ),
            ]
        };
        registry.register(ty_in(QUICK, true, "Window", window_props()));
        registry.register(ty_in(CONTROLS, true, "ApplicationWindow", window_props()));
        registry.register(ty(
            "Rectangle",
            vec![
                spec(
                    "Rectangle",
                    "color",
                    "Color",
                    K::Color,
                    V::Color(Rgba::rgb(0xffffff)),
                ),
                spec("Rectangle", "radius", "Radius", K::Number, V::Number(0.)),
                spec(
                    "Rectangle",
                    "border.width",
                    "Border width",
                    K::Number,
                    V::Number(0.),
                ),
                spec(
                    "Rectangle",
                    "border.color",
                    "Border color",
                    K::Color,
                    black.clone(),
                ),
            ],
        ));
        // Image and AnimatedImage share how they place their picture.
        let image_specs = |group: &'static str, fill: bool| {
            let mut specs = vec![spec(
                group,
                "source",
                "Source",
                K::Url,
                V::Url(String::new()),
            )];
            if fill {
                specs.push(spec(
                    group,
                    "fillMode",
                    "Fill mode",
                    K::Enum(FILL_MODE),
                    V::Enum("Stretch".into()),
                ));
                specs.push(spec(
                    group,
                    "horizontalAlignment",
                    "Alignment H",
                    K::Enum(IMAGE_H_ALIGN),
                    V::Enum("AlignHCenter".into()),
                ));
                specs.push(spec(
                    group,
                    "verticalAlignment",
                    "Alignment V",
                    K::Enum(V_ALIGN),
                    V::Enum("AlignVCenter".into()),
                ));
                specs.push(spec(
                    group,
                    "sourceSize",
                    "Source size",
                    K::Size,
                    V::Size(crate::Vec2::default()),
                ));
            }
            specs.push(spec(group, "mirror", "Mirror", K::Bool, V::Bool(false)));
            specs.push(spec(group, "smooth", "Smooth", K::Bool, V::Bool(true)));
            specs.push(spec(group, "mipmap", "Mipmap", K::Bool, V::Bool(false)));
            specs.push(spec(group, "cache", "Cache", K::Bool, V::Bool(true)));
            specs.push(spec(
                group,
                "asynchronous",
                "Asynchronous",
                K::Bool,
                V::Bool(false),
            ));
            specs
        };
        // Text, TextEdit and TextInput share their text properties; TextInput is one
        // line, so it has no wrapping, eliding or text format.
        let text_specs = |group: &'static str, default: &str, multi_line: bool| {
            let mut specs = vec![
                spec(group, "text", "Text", K::String, V::String(default.into())),
                spec(group, "color", "Color", K::Color, black.clone()),
                spec("Font", "font.pixelSize", "Size", K::Int, V::Int(14)),
                spec("Font", "font.bold", "Bold", K::Bool, V::Bool(false)),
                spec("Font", "font.italic", "Italic", K::Bool, V::Bool(false)),
                spec(
                    "Font",
                    "font.weight",
                    "Weight",
                    K::Enum(FONT_WEIGHT),
                    V::Enum("Font.Normal".into()),
                ),
                spec(
                    "Font",
                    "font.underline",
                    "Underline",
                    K::Bool,
                    V::Bool(false),
                ),
                spec(
                    "Font",
                    "font.strikeout",
                    "Strikeout",
                    K::Bool,
                    V::Bool(false),
                ),
                spec(
                    "Font",
                    "font.family",
                    "Family",
                    K::String,
                    V::String(String::new()),
                ),
                spec(
                    group,
                    "horizontalAlignment",
                    "H align",
                    K::Enum(H_ALIGN),
                    V::Enum("AlignLeft".into()),
                ),
                spec(
                    group,
                    "verticalAlignment",
                    "V align",
                    K::Enum(V_ALIGN),
                    V::Enum("AlignTop".into()),
                ),
            ];
            if multi_line {
                specs.push(spec(
                    group,
                    "wrapMode",
                    "Wrap",
                    K::Enum(WRAP_MODE),
                    V::Enum("NoWrap".into()),
                ));
                specs.push(spec(
                    group,
                    "textFormat",
                    "Format",
                    K::Enum(TEXT_FORMAT),
                    V::Enum(
                        if group == "Text" {
                            "AutoText"
                        } else {
                            "PlainText"
                        }
                        .into(),
                    ),
                ));
            }
            if group == "Text" {
                specs.push(spec(
                    group,
                    "elide",
                    "Elide",
                    K::Enum(ELIDE),
                    V::Enum("ElideNone".into()),
                ));
            }
            if group == "Text Input" {
                specs.push(spec(
                    group,
                    "maximumLength",
                    "Max length",
                    K::Int,
                    V::Int(32767),
                ));
                specs.push(spec(
                    group,
                    "echoMode",
                    "Echo mode",
                    K::Enum(ECHO_MODE),
                    V::Enum("Normal".into()),
                ));
            }
            if group != "Text" {
                specs.push(spec(
                    group,
                    "readOnly",
                    "Read only",
                    K::Bool,
                    V::Bool(false),
                ));
                specs.push(spec(
                    group,
                    "selectionColor",
                    "Selection color",
                    K::Color,
                    V::Color(Rgba::rgb(0x000080)),
                ));
            }
            specs
        };
        registry.register(ty("Text", text_specs("Text", "Text", true)));
        registry.register(ty("Image", image_specs("Image", true)));
        registry.register(ty(
            "Row",
            vec![spec(
                "Layout",
                "spacing",
                "Spacing",
                K::Number,
                V::Number(0.),
            )],
        ));
        registry.register(ty(
            "Column",
            vec![spec(
                "Layout",
                "spacing",
                "Spacing",
                K::Number,
                V::Number(0.),
            )],
        ));
        registry.register(ty(
            "Grid",
            vec![
                spec("Layout", "columns", "Columns", K::Int, V::Int(4)),
                spec("Layout", "rows", "Rows", K::Int, V::Int(-1)),
                spec("Layout", "spacing", "Spacing", K::Number, V::Number(0.)),
            ],
        ));
        // QtQuick.Layouts.
        for name in ["RowLayout", "ColumnLayout"] {
            registry.register(ty(
                name,
                vec![spec(
                    "Layout",
                    "spacing",
                    "Spacing",
                    K::Number,
                    V::Number(5.),
                )],
            ));
        }
        registry.register(ty(
            "GridLayout",
            vec![
                spec("Layout", "columns", "Columns", K::Int, V::Int(-1)),
                spec("Layout", "rows", "Rows", K::Int, V::Int(-1)),
                spec(
                    "Layout",
                    "columnSpacing",
                    "Column spacing",
                    K::Number,
                    V::Number(5.),
                ),
                spec(
                    "Layout",
                    "rowSpacing",
                    "Row spacing",
                    K::Number,
                    V::Number(5.),
                ),
            ],
        ));
        registry.register(ty(
            "TextField",
            vec![
                spec(
                    "TextField",
                    "text",
                    "Text",
                    K::String,
                    V::String(String::new()),
                ),
                spec(
                    "TextField",
                    "placeholderText",
                    "Placeholder",
                    K::String,
                    V::String(String::new()),
                ),
            ],
        ));
        registry.register(ty(
            "Button",
            vec![
                spec(
                    "Button",
                    "text",
                    "Text",
                    K::String,
                    V::String("Button".into()),
                ),
                spec("Button", "checkable", "Checkable", K::Bool, V::Bool(false)),
                spec("Button", "enabled", "Enabled", K::Bool, V::Bool(true)),
            ],
        ));
        registry.register(ty_in(
            crate::multi_effect::EFFECTS_MODULE,
            false,
            crate::multi_effect::MULTI_EFFECT,
            crate::multi_effect::own_props(),
        ));
        for info in crate::studio_shapes::types(ty_in) {
            registry.register(info);
        }
        register_more(&mut registry, ty_in);
        registry.register(ty("TextEdit", text_specs("Text Edit", "Text Edit", true)));
        let mut animated = image_specs("Animated Image", true);
        animated.extend([
            spec(
                "Animated Image",
                "playing",
                "Playing",
                K::Bool,
                V::Bool(true),
            ),
            spec(
                "Animated Image",
                "paused",
                "Paused",
                K::Bool,
                V::Bool(false),
            ),
            spec("Animated Image", "speed", "Speed", K::Number, V::Number(1.)),
            spec(
                "Animated Image",
                "currentFrame",
                "Current frame",
                K::Int,
                V::Int(0),
            ),
        ]);
        registry.register(ty("AnimatedImage", animated));
        let mut border = image_specs("Border Image", false);
        border.extend([
            spec(
                "Border Image",
                "border.left",
                "Border left",
                K::Int,
                V::Int(0),
            ),
            spec(
                "Border Image",
                "border.right",
                "Border right",
                K::Int,
                V::Int(0),
            ),
            spec(
                "Border Image",
                "border.top",
                "Border top",
                K::Int,
                V::Int(0),
            ),
            spec(
                "Border Image",
                "border.bottom",
                "Border bottom",
                K::Int,
                V::Int(0),
            ),
            spec(
                "Border Image",
                "horizontalTileMode",
                "Tile mode H",
                K::Enum(TILE_MODE),
                V::Enum("Stretch".into()),
            ),
            spec(
                "Border Image",
                "verticalTileMode",
                "Tile mode V",
                K::Enum(TILE_MODE),
                V::Enum("Stretch".into()),
            ),
        ]);
        registry.register(ty("BorderImage", border));
        registry.register(ty(
            "TextInput",
            text_specs("Text Input", "Text Input", false),
        ));
        registry.register(TypeInfo {
            name: crate::list_model::LIST_MODEL,
            module: QUICK,
            container: false,
            visual: false,
            props: Vec::new(),
        });
        for info in crate::logic_helper::types() {
            registry.register(info);
        }
        for info in crate::animation::types() {
            registry.register(info);
        }
        registry.register(TypeInfo {
            name: crate::document::STATE_GROUP,
            module: QUICK,
            container: false,
            visual: false,
            props: vec![PropSpec {
                name: "state",
                label: "Current state",
                group: "State Group",
                kind: PropKind::String,
                default: PropValue::String(String::new()),
            }],
        });
        registry
    }
}

const QUICK: &str = "QtQuick";
const CONTROLS: &str = "QtQuick.Controls";
const LAYOUTS: &str = "QtQuick.Layouts";

/// The rest of the types the Components library offers: more of QtQuick, the positioners,
/// Qt Quick Layouts, views, instancers and Qt Quick Controls. Each lists the handful of
/// properties a designer sets most; anything else in a file is kept as text.
fn register_more(
    registry: &mut TypeRegistry,
    ty: impl Fn(&'static str, bool, &'static str, Vec<PropSpec>) -> TypeInfo,
) {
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
    let num =
        |group, name, label, default: f64| p(group, name, label, K::Number, V::Number(default));
    let int = |group, name, label, default: i64| p(group, name, label, K::Int, V::Int(default));
    let flag = |group, name, label, default: bool| p(group, name, label, K::Bool, V::Bool(default));
    let string = |group, name, label, default: &str| {
        p(group, name, label, K::String, V::String(default.into()))
    };
    let black = || V::Color(Rgba::rgb(0x000000));
    const ORIENTATION: &[&str] = &["Vertical", "Horizontal"];
    // Values with their own qualifier, written as they are.
    const MOUSE_BUTTONS: &[&str] = &[
        "Qt.LeftButton",
        "Qt.RightButton",
        "Qt.MiddleButton",
        "Qt.LeftButton | Qt.RightButton",
        "Qt.AllButtons",
        "Qt.NoButton",
    ];
    const CURSOR_SHAPES: &[&str] = &[
        "Qt.ArrowCursor",
        "Qt.PointingHandCursor",
        "Qt.IBeamCursor",
        "Qt.CrossCursor",
        "Qt.OpenHandCursor",
        "Qt.ClosedHandCursor",
        "Qt.SizeHorCursor",
        "Qt.SizeVerCursor",
        "Qt.SizeAllCursor",
        "Qt.WaitCursor",
        "Qt.ForbiddenCursor",
        "Qt.BlankCursor",
    ];
    const DRAG_AXES: &[&str] = &["Drag.XAxis", "Drag.YAxis", "Drag.XAndYAxis"];
    const FLICK_DIRECTIONS: &[&str] = &[
        "AutoFlickDirection",
        "AutoFlickIfNeeded",
        "HorizontalFlick",
        "VerticalFlick",
        "HorizontalAndVerticalFlick",
    ];
    const BOUNDS_BEHAVIORS: &[&str] = &[
        "StopAtBounds",
        "DragOverBounds",
        "OvershootBounds",
        "DragAndOvershootBounds",
    ];

    let text_props = |group: &'static str| {
        vec![
            string(group, "text", "Text", ""),
            p(group, "color", "Color", K::Color, black()),
            int("Font", "font.pixelSize", "Size", 14),
            flag("Font", "font.bold", "Bold", false),
        ]
    };
    let range = |group: &'static str, to: f64, value: f64| {
        vec![
            num(group, "from", "From", 0.),
            num(group, "to", "To", to),
            num(group, "value", "Value", value),
        ]
    };
    let labelled = |group: &'static str, checked: bool| {
        let mut props = vec![string(group, "text", "Text", "")];
        if checked {
            props.push(flag(group, "checked", "Checked", false));
        }
        props.push(flag(group, "enabled", "Enabled", true));
        props
    };

    let types = [
        // QtQuick basics.
        ty(
            QUICK,
            true,
            "MouseArea",
            vec![
                flag("Mouse Area", "enabled", "Enabled", true),
                flag("Mouse Area", "hoverEnabled", "Hover enabled", false),
                p(
                    "Mouse Area",
                    "acceptedButtons",
                    "Buttons",
                    K::Enum(MOUSE_BUTTONS),
                    V::Enum("Qt.LeftButton".into()),
                ),
                p(
                    "Mouse Area",
                    "cursorShape",
                    "Cursor",
                    K::Enum(CURSOR_SHAPES),
                    V::Enum("Qt.ArrowCursor".into()),
                ),
                int("Mouse Area", "pressAndHoldInterval", "Hold interval", 800),
                flag("Mouse Area", "propagateComposedEvents", "Propagate", false),
                flag("Mouse Area", "preventStealing", "No stealing", false),
                flag(
                    "Mouse Area",
                    "scrollGestureEnabled",
                    "Scroll gestures",
                    true,
                ),
                p(
                    "Drag",
                    "drag.target",
                    "Target",
                    K::ItemRef,
                    V::Binding(crate::Expr::new("null")),
                ),
                p(
                    "Drag",
                    "drag.axis",
                    "Axis",
                    K::Enum(DRAG_AXES),
                    V::Enum("Drag.XAndYAxis".into()),
                ),
                num("Drag", "drag.threshold", "Threshold", 10.),
                flag("Drag", "drag.filterChildren", "Filter children", false),
                flag("Drag", "drag.smoothed", "Smoothed", true),
            ],
        ),
        ty(
            QUICK,
            true,
            "FocusScope",
            vec![
                flag("Focus Scope", "focus", "Focus", false),
                flag("Focus Scope", "activeFocusOnTab", "Focus on Tab", false),
            ],
        ),
        ty(
            QUICK,
            true,
            "Flickable",
            vec![
                num("Flickable", "contentWidth", "Content width", -1.),
                num("Flickable", "contentHeight", "Content height", -1.),
                num("Flickable", "contentX", "Content X", 0.),
                num("Flickable", "contentY", "Content Y", 0.),
                p(
                    "Flickable",
                    "flickableDirection",
                    "Direction",
                    K::Enum(FLICK_DIRECTIONS),
                    V::Enum("AutoFlickDirection".into()),
                ),
                p(
                    "Flickable",
                    "boundsBehavior",
                    "Bounds",
                    K::Enum(BOUNDS_BEHAVIORS),
                    V::Enum("DragAndOvershootBounds".into()),
                ),
                flag("Flickable", "interactive", "Interactive", true),
                num("Flickable", "flickDeceleration", "Deceleration", 1500.),
                num("Flickable", "maximumFlickVelocity", "Max velocity", 2500.),
                int("Flickable", "pressDelay", "Press delay", 0),
                flag("Flickable", "pixelAligned", "Pixel aligned", false),
            ],
        ),
        // Positioners (Row and Column are registered above).
        ty(
            QUICK,
            true,
            "Grid",
            vec![
                int("Layout", "columns", "Columns", 4),
                num("Layout", "spacing", "Spacing", 0.),
            ],
        ),
        ty(
            QUICK,
            true,
            "Flow",
            vec![num("Layout", "spacing", "Spacing", 0.)],
        ),
        // Qt Quick Layouts.
        ty(
            LAYOUTS,
            true,
            "RowLayout",
            vec![num("Layout", "spacing", "Spacing", 5.)],
        ),
        ty(
            LAYOUTS,
            true,
            "ColumnLayout",
            vec![num("Layout", "spacing", "Spacing", 5.)],
        ),
        // Stands in a layout for its `target`, which the layout then places there.
        ty(LAYOUTS, false, "LayoutItemProxy", vec![]),
        ty(
            LAYOUTS,
            true,
            "GridLayout",
            vec![
                int("Layout", "columns", "Columns", -1),
                num("Layout", "rowSpacing", "Row spacing", 5.),
                num("Layout", "columnSpacing", "Column spacing", 5.),
            ],
        ),
        ty(
            LAYOUTS,
            true,
            "StackLayout",
            vec![int("Layout", "currentIndex", "Current index", -1)],
        ),
        // Views and instancers.
        ty(
            QUICK,
            false,
            "ListView",
            vec![
                int("List View", "model", "Model", 0),
                num("List View", "spacing", "Spacing", 0.),
                p(
                    "List View",
                    "orientation",
                    "Orientation",
                    K::Enum(ORIENTATION),
                    V::Enum("Vertical".into()),
                ),
            ],
        ),
        ty(
            QUICK,
            false,
            "GridView",
            vec![
                int("Grid View", "model", "Model", 0),
                num("Grid View", "cellWidth", "Cell width", 100.),
                num("Grid View", "cellHeight", "Cell height", 100.),
            ],
        ),
        ty(
            QUICK,
            false,
            "PathView",
            vec![
                int("Path View", "model", "Model", 0),
                flag("Path View", "interactive", "Interactive", true),
            ],
        ),
        ty(
            QUICK,
            false,
            "Repeater",
            vec![int("Repeater", "model", "Model", 0)],
        ),
        ty(
            QUICK,
            false,
            "Loader",
            vec![
                p("Loader", "source", "Source", K::Url, V::Url(String::new())),
                flag("Loader", "active", "Active", true),
            ],
        ),
        // Qt Quick Controls.
        ty(CONTROLS, false, "Label", text_props("Label")),
        ty(CONTROLS, false, "CheckBox", labelled("Check Box", true)),
        ty(
            CONTROLS,
            false,
            "RadioButton",
            labelled("Radio Button", true),
        ),
        ty(CONTROLS, false, "Switch", labelled("Switch", true)),
        ty(
            CONTROLS,
            false,
            "RoundButton",
            labelled("Round Button", false),
        ),
        ty(
            CONTROLS,
            false,
            "ToolButton",
            labelled("Tool Button", false),
        ),
        ty(CONTROLS, false, "DelayButton", {
            let mut props = labelled("Delay Button", false);
            props.push(int("Delay Button", "delay", "Delay (ms)", 300));
            props
        }),
        ty(CONTROLS, false, "TabButton", labelled("Tab Button", false)),
        ty(
            CONTROLS,
            false,
            "ItemDelegate",
            labelled("Item Delegate", false),
        ),
        ty(CONTROLS, false, "MenuItem", labelled("Menu Item", true)),
        ty(
            CONTROLS,
            false,
            "CheckDelegate",
            labelled("Check Delegate", true),
        ),
        ty(
            CONTROLS,
            false,
            "RadioDelegate",
            labelled("Radio Delegate", true),
        ),
        ty(
            CONTROLS,
            false,
            "SwitchDelegate",
            labelled("Switch Delegate", true),
        ),
        ty(
            CONTROLS,
            false,
            "SwipeDelegate",
            labelled("Swipe Delegate", false),
        ),
        ty(CONTROLS, false, "Slider", {
            let mut props = range("Slider", 1., 0.5);
            props.push(p(
                "Slider",
                "orientation",
                "Orientation",
                K::Enum(&["Horizontal", "Vertical"]),
                V::Enum("Horizontal".into()),
            ));
            props
        }),
        ty(
            CONTROLS,
            false,
            "RangeSlider",
            vec![
                num("Range Slider", "from", "From", 0.),
                num("Range Slider", "to", "To", 1.),
                num("Range Slider", "first.value", "First value", 0.),
                num("Range Slider", "second.value", "Second value", 1.),
            ],
        ),
        ty(CONTROLS, false, "Dial", range("Dial", 1., 0.)),
        ty(CONTROLS, false, "ProgressBar", {
            let mut props = range("Progress Bar", 1., 0.);
            props.push(flag(
                "Progress Bar",
                "indeterminate",
                "Indeterminate",
                false,
            ));
            props
        }),
        ty(
            CONTROLS,
            false,
            "SpinBox",
            vec![
                int("Spin Box", "from", "From", 0),
                int("Spin Box", "to", "To", 99),
                int("Spin Box", "value", "Value", 0),
                flag("Spin Box", "editable", "Editable", false),
            ],
        ),
        ty(
            CONTROLS,
            false,
            "BusyIndicator",
            vec![flag("Busy Indicator", "running", "Running", true)],
        ),
        ty(
            CONTROLS,
            false,
            "ComboBox",
            vec![
                int("Combo Box", "currentIndex", "Current index", -1),
                flag("Combo Box", "editable", "Editable", false),
            ],
        ),
        ty(
            CONTROLS,
            false,
            "TextArea",
            vec![
                string("Text Area", "text", "Text", ""),
                string("Text Area", "placeholderText", "Placeholder", ""),
            ],
        ),
        ty(
            CONTROLS,
            false,
            "Tumbler",
            vec![int("Tumbler", "visibleItemCount", "Visible items", 5)],
        ),
        ty(
            CONTROLS,
            false,
            "PageIndicator",
            vec![
                int("Page Indicator", "count", "Count", 0),
                int("Page Indicator", "currentIndex", "Current index", 0),
            ],
        ),
        ty(
            CONTROLS,
            true,
            "TabBar",
            vec![int("Tab Bar", "currentIndex", "Current index", 0)],
        ),
        ty(CONTROLS, true, "ToolBar", vec![]),
        ty(CONTROLS, false, "ToolSeparator", vec![]),
        ty(CONTROLS, true, "Frame", vec![]),
        ty(
            CONTROLS,
            true,
            "GroupBox",
            vec![string("Group Box", "title", "Title", "")],
        ),
        ty(CONTROLS, true, "Pane", vec![]),
        ty(
            CONTROLS,
            true,
            "Page",
            vec![string("Page", "title", "Title", "")],
        ),
        ty(CONTROLS, true, "ScrollView", vec![]),
        ty(
            CONTROLS,
            true,
            "SwipeView",
            vec![int("Swipe View", "currentIndex", "Current index", 0)],
        ),
        ty(CONTROLS, false, "StackView", vec![]),
        ty(
            CONTROLS,
            true,
            "Control",
            vec![num("Control", "padding", "Padding", 0.)],
        ),
        ty(
            CONTROLS,
            true,
            "AbstractButton",
            vec![string("Button", "text", "Text", "")],
        ),
        // Popups open only as a file's root: elsewhere they are hidden until opened and
        // kept as code. See `crate::controls::is_popup`.
        ty(CONTROLS, true, "Popup", vec![]),
        ty(
            CONTROLS,
            true,
            "Dialog",
            vec![string("Dialog", "title", "Title", "")],
        ),
        ty(CONTROLS, true, "Menu", vec![]),
        ty(CONTROLS, true, "Drawer", vec![]),
        ty(
            CONTROLS,
            true,
            "ToolTip",
            vec![string("Tool Tip", "text", "Text", "")],
        ),
    ];
    for info in types {
        registry.register(info);
    }
}
