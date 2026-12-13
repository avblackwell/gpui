//! The Effect Composer's model: an effect built from a stack of nodes, such as Blur, Drop
//! Shadow and Colorize, each switched on or off and tuned with its own values.
//!
//! An effect is saved as a project component whose root is Qt Quick's `MultiEffect`, so
//! it is plain QML: the canvas draws it, the live preview runs it and instances apply it
//! to any 2D item. Nodes run in MultiEffect's fixed order. A switched-off node keeps its
//! values in the file as `// off:` comments, so it comes back when switched on.

use std::path::{Path, PathBuf};

use scene::{PropValue, Rgba};

/// What a node's value is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamKind {
    /// A number between the two bounds.
    Number(f64, f64),
    Color,
}

#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub prop: &'static str,
    pub label: &'static str,
    pub kind: ParamKind,
}

const fn n(prop: &'static str, label: &'static str, min: f64, max: f64) -> Param {
    Param {
        prop,
        label,
        kind: ParamKind::Number(min, max),
    }
}

const fn c(prop: &'static str, label: &'static str) -> Param {
    Param {
        prop,
        label,
        kind: ParamKind::Color,
    }
}

const BRIGHTNESS_CONTRAST: &[Param] = &[
    n("brightness", "Brightness", -1., 1.),
    n("contrast", "Contrast", -1., 1.),
];
const SATURATION: &[Param] = &[n("saturation", "Saturation", -1., 1.)];
const COLORIZE: &[Param] = &[
    n("colorization", "Amount", 0., 1.),
    c("colorizationColor", "Color"),
];
const BLUR: &[Param] = &[
    n("blur", "Blur", 0., 1.),
    n("blurMax", "Max radius", 0., 64.),
    n("blurMultiplier", "Multiplier", 0., 2.),
];
const SHADOW: &[Param] = &[
    n("shadowBlur", "Blur", 0., 1.),
    n("shadowOpacity", "Opacity", 0., 1.),
    n("shadowHorizontalOffset", "Offset X", -40., 40.),
    n("shadowVerticalOffset", "Offset Y", -40., 40.),
    n("shadowScale", "Scale", 0.5, 2.),
    c("shadowColor", "Color"),
];

/// The kinds of node, in the order MultiEffect applies them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    BrightnessContrast,
    Saturation,
    Colorize,
    Blur,
    Shadow,
}

impl NodeKind {
    pub const ALL: [NodeKind; 5] = [
        NodeKind::BrightnessContrast,
        NodeKind::Saturation,
        NodeKind::Colorize,
        NodeKind::Blur,
        NodeKind::Shadow,
    ];

    pub fn title(self) -> &'static str {
        match self {
            NodeKind::BrightnessContrast => "Brightness and Contrast",
            NodeKind::Saturation => "Saturation",
            NodeKind::Colorize => "Colorize",
            NodeKind::Blur => "Blur",
            NodeKind::Shadow => "Shadow",
        }
    }

    /// The boolean that switches the node on, for nodes MultiEffect has one for.
    pub fn switch(self) -> Option<&'static str> {
        match self {
            NodeKind::Blur => Some("blurEnabled"),
            NodeKind::Shadow => Some("shadowEnabled"),
            _ => None,
        }
    }

    pub fn params(self) -> &'static [Param] {
        match self {
            NodeKind::BrightnessContrast => BRIGHTNESS_CONTRAST,
            NodeKind::Saturation => SATURATION,
            NodeKind::Colorize => COLORIZE,
            NodeKind::Blur => BLUR,
            NodeKind::Shadow => SHADOW,
        }
    }

    fn of_prop(prop: &str) -> Option<NodeKind> {
        NodeKind::ALL.into_iter().find(|kind| {
            kind.switch() == Some(prop) || kind.params().iter().any(|p| p.prop == prop)
        })
    }
}

/// The nodes the library offers: a name and the node it adds, with its starting values.
pub fn library() -> Vec<(&'static str, Node)> {
    let num = |prop: &'static str, n: f64| (prop, PropValue::Number(n));
    let color = |prop: &'static str, c: u32| (prop, PropValue::Color(Rgba::rgb(c)));
    let node = |kind, values: Vec<(&'static str, PropValue)>| Node {
        kind,
        enabled: true,
        values,
    };
    vec![
        (
            "Blur",
            node(
                NodeKind::Blur,
                vec![
                    num("blur", 0.5),
                    num("blurMax", 32.),
                    num("blurMultiplier", 0.),
                ],
            ),
        ),
        (
            "Drop Shadow",
            node(
                NodeKind::Shadow,
                vec![
                    num("shadowBlur", 0.6),
                    num("shadowOpacity", 0.8),
                    num("shadowHorizontalOffset", 6.),
                    num("shadowVerticalOffset", 6.),
                    num("shadowScale", 1.),
                    color("shadowColor", 0x000000),
                ],
            ),
        ),
        (
            "Glow",
            node(
                NodeKind::Shadow,
                vec![
                    num("shadowBlur", 1.),
                    num("shadowOpacity", 1.),
                    num("shadowHorizontalOffset", 0.),
                    num("shadowVerticalOffset", 0.),
                    num("shadowScale", 1.05),
                    color("shadowColor", 0x00d0ff),
                ],
            ),
        ),
        (
            "Colorize",
            node(
                NodeKind::Colorize,
                vec![
                    num("colorization", 0.6),
                    color("colorizationColor", 0x2d9cdb),
                ],
            ),
        ),
        (
            "Brightness and Contrast",
            node(
                NodeKind::BrightnessContrast,
                vec![num("brightness", 0.15), num("contrast", 0.2)],
            ),
        ),
        (
            "Saturation",
            node(NodeKind::Saturation, vec![num("saturation", -1.)]),
        ),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    pub enabled: bool,
    pub values: Vec<(&'static str, PropValue)>,
}

impl Node {
    pub fn number(&self, prop: &str) -> f64 {
        match self.value(prop) {
            Some(PropValue::Number(n)) => *n,
            Some(PropValue::Int(n)) => *n as f64,
            _ => 0.,
        }
    }

    pub fn value(&self, prop: &str) -> Option<&PropValue> {
        self.values.iter().find(|(p, _)| *p == prop).map(|(_, v)| v)
    }

    pub fn set(&mut self, prop: &'static str, value: PropValue) {
        match self.values.iter_mut().find(|(p, _)| *p == prop) {
            Some(slot) => slot.1 = value,
            None => self.values.push((prop, value)),
        }
    }
}

/// An effect: its nodes, at most one of each kind, kept in MultiEffect's order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Composition {
    pub nodes: Vec<Node>,
}

impl Composition {
    pub fn has(&self, kind: NodeKind) -> bool {
        self.nodes.iter().any(|n| n.kind == kind)
    }

    /// Adds `node`, or replaces the node of its kind.
    pub fn add(&mut self, node: Node) {
        self.nodes.retain(|n| n.kind != node.kind);
        self.nodes.push(node);
        self.nodes
            .sort_by_key(|n| NodeKind::ALL.iter().position(|k| *k == n.kind));
    }

    pub fn remove(&mut self, kind: NodeKind) {
        self.nodes.retain(|n| n.kind != kind);
    }

    /// The properties to set on a MultiEffect for the switched-on nodes.
    pub fn values(&self) -> Vec<(&'static str, PropValue)> {
        let mut values = Vec::new();
        for node in self.nodes.iter().filter(|n| n.enabled) {
            if let Some(switch) = node.kind.switch() {
                values.push((switch, PropValue::Bool(true)));
            }
            values.extend(node.values.iter().cloned());
        }
        values
    }

    /// The effect's component file.
    pub fn to_qml(&self) -> String {
        let mut text = String::from(
            "// Made with the Effect Composer.\nimport QtQuick\nimport QtQuick.Effects\n\nMultiEffect {\n",
        );
        for (ix, node) in self.nodes.iter().enumerate() {
            if ix > 0 {
                text.push('\n');
            }
            text.push_str(&format!("    // {}\n", node.kind.title()));
            let prefix = if node.enabled { "" } else { "// off: " };
            if let Some(switch) = node.kind.switch() {
                // A switched-off node with a switch stays in the file, switched off.
                text.push_str(&format!("    {switch}: {}\n", node.enabled));
                for (prop, value) in &node.values {
                    text.push_str(&format!("    {prop}: {}\n", qml_value(value)));
                }
            } else {
                for (prop, value) in &node.values {
                    text.push_str(&format!("    {prefix}{prop}: {}\n", qml_value(value)));
                }
            }
        }
        text.push_str("}\n");
        text
    }

    /// Reads an effect file. `None` when the file is not a MultiEffect.
    pub fn from_qml(text: &str) -> Option<Composition> {
        let mut depth = 0usize;
        let mut root_seen = false;
        let mut composition = Composition::default();
        for line in text.lines() {
            let trimmed = line.trim();
            if !root_seen {
                if trimmed.starts_with("MultiEffect") && trimmed.ends_with('{') {
                    root_seen = true;
                    depth = 1;
                } else if trimmed.ends_with('{') {
                    return None;
                }
                continue;
            }
            if depth == 1 {
                let (enabled, body) = match trimmed.strip_prefix("// off:") {
                    Some(rest) => (false, rest.trim()),
                    None => (true, trimmed),
                };
                if let Some((prop, value)) = body.split_once(':') {
                    let prop = prop.trim();
                    if !body.starts_with("//") {
                        composition.read_prop(prop, value.trim(), enabled);
                    }
                }
            }
            depth += trimmed.matches('{').count();
            depth = depth.saturating_sub(trimmed.matches('}').count());
            if depth == 0 {
                break;
            }
        }
        root_seen.then_some(composition)
    }

    fn read_prop(&mut self, prop: &str, value: &str, enabled: bool) {
        let Some(kind) = NodeKind::of_prop(prop) else {
            return;
        };
        let index = match self.nodes.iter().position(|n| n.kind == kind) {
            Some(index) => index,
            None => {
                self.add(Node {
                    kind,
                    enabled,
                    values: Vec::new(),
                });
                self.nodes.iter().position(|n| n.kind == kind).unwrap()
            }
        };
        let node = &mut self.nodes[index];
        if kind.switch() == Some(prop) {
            node.enabled = value == "true";
            return;
        }
        let Some(param) = kind.params().iter().find(|p| p.prop == prop) else {
            return;
        };
        let parsed = match param.kind {
            ParamKind::Number(..) => value.parse::<f64>().ok().map(PropValue::Number),
            ParamKind::Color => Rgba::from_hex(value.trim_matches('"')).map(PropValue::Color),
        };
        if let Some(parsed) = parsed {
            node.set(param.prop, parsed);
        }
        if kind.switch().is_none() {
            node.enabled = enabled;
        }
    }
}

fn qml_value(value: &PropValue) -> String {
    match value {
        PropValue::Number(n) => {
            let rounded = (n * 1000.).round() / 1000.;
            if rounded == rounded.trunc() {
                format!("{rounded:.0}")
            } else {
                format!("{rounded}")
            }
        }
        PropValue::Color(c) => format!("\"{}\"", c.to_hex()),
        PropValue::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// The effects saved in `dir`: component files whose root is a MultiEffect, by name.
pub fn effects_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "qml"))
        .filter_map(|path| {
            let name = path.file_stem()?.to_str()?.to_string();
            if !scene::components::is_component_name(&name) {
                return None;
            }
            let text = std::fs::read_to_string(&path).ok()?;
            Composition::from_qml(&text)?;
            Some((name, path))
        })
        .collect();
    found.sort();
    found
}

/// The QML of the Effect Composer's preview: a sample with the effect over it.
pub fn preview_qml(composition: &Composition, width: f64, height: f64) -> String {
    let mut effect = String::new();
    for (prop, value) in composition.values() {
        effect.push_str(&format!("        {prop}: {}\n", qml_value(&value)));
    }
    let (w, h) = (width * 0.5, height * 0.5);
    format!(
        "import QtQuick\nimport QtQuick.Effects\n\nRectangle {{\n    width: {width}\n    height: {height}\n    color: \"#3a3a3a\"\n\n    Item {{\n        id: sample\n        x: {x}\n        y: {y}\n        width: {w}\n        height: {h}\n        visible: false\n\n        Rectangle {{\n            width: parent.width\n            height: parent.height\n            radius: 14\n            color: \"#41cd52\"\n        }}\n        Rectangle {{\n            x: parent.width * 0.55\n            y: parent.height * 0.2\n            width: parent.height * 0.6\n            height: parent.height * 0.6\n            radius: width / 2\n            color: \"#f5c242\"\n        }}\n        Text {{\n            x: 14\n            y: parent.height - 34\n            text: \"Qt\"\n            color: \"white\"\n            font.pixelSize: 22\n            font.bold: true\n        }}\n    }}\n\n    MultiEffect {{\n        source: sample\n        anchors.fill: sample\n{effect}    }}\n}}\n",
        x = (width - w) / 2.,
        y = (height - h) / 2.,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Composition {
        let mut composition = Composition::default();
        let lib = library();
        composition.add(lib[1].1.clone()); // Drop Shadow
        composition.add(lib[0].1.clone()); // Blur
        let mut colorize = lib[3].1.clone();
        colorize.enabled = false;
        composition.add(colorize);
        composition
    }

    #[test]
    fn nodes_keep_multi_effects_order_and_one_of_each_kind() {
        let mut composition = sample();
        let kinds: Vec<NodeKind> = composition.nodes.iter().map(|n| n.kind).collect();
        assert_eq!(
            kinds,
            vec![NodeKind::Colorize, NodeKind::Blur, NodeKind::Shadow]
        );
        // Glow replaces Drop Shadow: both are the shadow node.
        composition.add(library()[2].1.clone());
        assert_eq!(composition.nodes.len(), 3);
        assert_eq!(
            composition.nodes[2].value("shadowColor"),
            Some(&PropValue::Color(Rgba::rgb(0x00d0ff)))
        );
    }

    #[test]
    fn the_file_round_trips_with_switched_off_nodes() {
        let composition = sample();
        let text = composition.to_qml();
        assert!(text.contains("MultiEffect {"));
        assert!(text.contains("    blurEnabled: true\n"));
        assert!(text.contains("    // off: colorization: 0.6\n"));
        assert!(text.contains("    shadowColor: \"#000000\"\n"));
        assert_eq!(Composition::from_qml(&text), Some(composition.clone()));

        // Switching the shadow off keeps its values.
        let mut off = composition;
        off.nodes[2].enabled = false;
        let text = off.to_qml();
        assert!(text.contains("    shadowEnabled: false\n"));
        assert_eq!(Composition::from_qml(&text), Some(off.clone()));
        assert!(!off.values().iter().any(|(p, _)| p.starts_with("shadow")));
        assert!(!off.values().iter().any(|(p, _)| *p == "colorization"));
    }

    #[test]
    fn other_files_are_not_effects() {
        assert_eq!(
            Composition::from_qml("import QtQuick\n\nRectangle {\n    width: 10\n}\n"),
            None
        );
        let hand = "import QtQuick.Effects\nMultiEffect {\n    blurEnabled: true\n    blur: 1\n    Behavior on blur { NumberAnimation {} }\n}\n";
        let read = Composition::from_qml(hand).unwrap();
        assert_eq!(read.nodes.len(), 1);
        assert_eq!(read.nodes[0].number("blur"), 1.);
    }

    #[test]
    fn saved_effects_load_as_components_the_canvas_knows_as_effects() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("SoftGlow.qml"), sample().to_qml()).unwrap();
        std::fs::write(
            dir.path().join("Card.qml"),
            "import QtQuick\nRectangle {}\n",
        )
        .unwrap();
        let effects = effects_in(dir.path());
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].0, "SoftGlow");
        let types =
            scene::components::project_types(dir.path(), &scene::TypeRegistry::builtin(), None);
        let info = types.get("SoftGlow").expect("the effect is a component");
        assert!(scene::multi_effect::is_effect_type(info));
        assert_eq!(info.prop("blur").unwrap().default, PropValue::Number(0.5));
        assert!(!scene::multi_effect::is_effect_type(
            types.get("Card").unwrap()
        ));
    }

    #[test]
    fn the_preview_loads() {
        let text = preview_qml(&sample(), 240., 160.);
        scene::SceneDocument::from_qml(&text).unwrap();
    }
}
