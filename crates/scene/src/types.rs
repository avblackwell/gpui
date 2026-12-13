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
}

impl TypeRegistry {
    pub fn get(&self, name: &str) -> Option<&TypeInfo> {
        self.types.iter().find(|info| info.name == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &TypeInfo> {
        self.types.iter()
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
        let ty = |name: &'static str, own: Vec<PropSpec>| {
            let mut props = item_props();
            props.extend(own);
            TypeInfo { name, props }
        };
        const H_ALIGN: &[&str] = &["AlignLeft", "AlignHCenter", "AlignRight", "AlignJustify"];
        const V_ALIGN: &[&str] = &["AlignTop", "AlignVCenter", "AlignBottom"];
        const WRAP_MODE: &[&str] = &["NoWrap", "WordWrap", "WrapAnywhere", "Wrap"];
        const ELIDE: &[&str] = &["ElideNone", "ElideLeft", "ElideMiddle", "ElideRight"];
        const FILL_MODE: &[&str] = &["Stretch", "PreserveAspectFit", "PreserveAspectCrop", "Tile"];
        let black = V::Color(Rgba::rgb(0x000000));

        let mut registry = Self::default();
        registry.register(ty("Item", vec![]));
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
        registry.register(ty(
            "Text",
            vec![
                spec("Text", "text", "Text", K::String, V::String("Text".into())),
                spec("Text", "color", "Color", K::Color, black.clone()),
                spec("Font", "font.pixelSize", "Size", K::Int, V::Int(14)),
                spec("Font", "font.bold", "Bold", K::Bool, V::Bool(false)),
                spec("Font", "font.italic", "Italic", K::Bool, V::Bool(false)),
                spec(
                    "Font",
                    "font.family",
                    "Family",
                    K::String,
                    V::String(String::new()),
                ),
                spec(
                    "Text",
                    "horizontalAlignment",
                    "H align",
                    K::Enum(H_ALIGN),
                    V::Enum("AlignLeft".into()),
                ),
                spec(
                    "Text",
                    "verticalAlignment",
                    "V align",
                    K::Enum(V_ALIGN),
                    V::Enum("AlignTop".into()),
                ),
                spec(
                    "Text",
                    "wrapMode",
                    "Wrap",
                    K::Enum(WRAP_MODE),
                    V::Enum("NoWrap".into()),
                ),
                spec(
                    "Text",
                    "elide",
                    "Elide",
                    K::Enum(ELIDE),
                    V::Enum("ElideNone".into()),
                ),
            ],
        ));
        registry.register(ty(
            "Image",
            vec![
                spec("Image", "source", "Source", K::Url, V::Url(String::new())),
                spec(
                    "Image",
                    "fillMode",
                    "Fill mode",
                    K::Enum(FILL_MODE),
                    V::Enum("Stretch".into()),
                ),
            ],
        ));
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
        registry
    }
}
