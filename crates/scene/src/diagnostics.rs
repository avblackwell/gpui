//! Problems in a scene that the editor lists in its Issues view: bindings that read names
//! nothing defines, and types the editor does not know.

use crate::{Evaluator, ItemId, PropValue, SceneDocument};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    /// The item the problem is on, to select it.
    pub item: Option<ItemId>,
    pub message: String,
}

/// Every problem found in `doc`, errors first, in file order within each severity.
pub fn check(doc: &SceneDocument) -> Vec<Diagnostic> {
    let eval = Evaluator::new(doc, None);
    let mut out = Vec::new();
    for (id, _) in doc.flatten() {
        let Some(item) = doc.item(id) else { continue };
        let label = if item.name.is_empty() {
            item.type_name.to_string()
        } else {
            item.name.clone()
        };
        for type_name in doc.kept_objects(id) {
            let unqualified = type_name.rsplit('.').next().unwrap_or(&type_name);
            if !is_non_visual(unqualified) && !doc.types().is_non_visual(unqualified) {
                out.push(Diagnostic {
                    severity: Severity::Warning,
                    item: Some(id),
                    message: format!(
                        "{type_name} in {label} is not a type the editor knows, so it is kept as code and the 2D view does not draw it."
                    ),
                });
            }
        }
        let mut bindings: Vec<(String, String)> = item
            .props
            .iter()
            .filter_map(|(name, value)| match value {
                PropValue::Binding(expr) => Some((name.to_string(), expr.source.clone())),
                _ => None,
            })
            .collect();
        bindings.extend(
            doc.file_bindings(id)
                .into_iter()
                .filter(|(name, _)| !is_handler(name)),
        );
        bindings.extend(
            item.custom
                .iter()
                .filter_map(|p| Some((p.name.clone(), p.value.as_ref()?.source.clone()))),
        );
        for state in doc.states() {
            for ((target, name), value) in &state.overrides {
                if let (true, PropValue::Binding(expr)) = (*target == id, value) {
                    bindings.push((format!("{name} in {}", state.name), expr.source.clone()));
                }
            }
        }
        for (prop, source) in bindings {
            for name in eval.unresolved_names(id, &source) {
                out.push(Diagnostic {
                    severity: Severity::Error,
                    item: Some(id),
                    message: format!("{label}.{prop}: {name} is not defined."),
                });
            }
        }
    }
    out.sort_by_key(|d| d.severity);
    out
}

/// Whether `type_name` is a QML type that draws nothing.
pub(crate) fn is_non_visual(type_name: &str) -> bool {
    NON_VISUAL.contains(&type_name)
}

/// QML types the editor keeps as code that draw nothing, so leaving them off the 2D
/// view is not a problem.
const NON_VISUAL: &[&str] = &[
    "Timer",
    "Behavior",
    "Binding",
    "Component",
    "Connections",
    "QtObject",
    "FontLoader",
    "Shortcut",
    "Instantiator",
    "NumberAnimation",
    "ColorAnimation",
    "PropertyAnimation",
    "RotationAnimation",
    "SequentialAnimation",
    "ParallelAnimation",
    "PauseAnimation",
    "ScriptAction",
    "PropertyAction",
    "SmoothedAnimation",
    "SpringAnimation",
    "Keys",
    // Popups are hidden until opened, so the app does not show them at first either.
    "Popup",
    "Dialog",
    "Menu",
    "Drawer",
    "ToolTip",
    "MessageDialog",
    "FileDialog",
    "FolderDialog",
    "ColorDialog",
    "FontDialog",
    // Input handlers and other objects with nothing to draw.
    "TapHandler",
    "DragHandler",
    "HoverHandler",
    "PointHandler",
    "WheelHandler",
    "PinchHandler",
    "ButtonGroup",
    "Action",
    "ActionGroup",
    "Settings",
    "SoundEffect",
    "MediaPlayer",
    // Objects other items refer to by id.
    "Gradient",
    "XmlListModel",
    "PositionSource",
    "Synchronizer",
    "MediaDevices",
    "CameraPermission",
    "LocationPermission",
    "MicrophonePermission",
    // A DropArea only takes drops, and a chart's axes and series are read by the chart.
    "DropArea",
    "ValueAxis",
    "BarCategoryAxis",
    "DateTimeAxis",
    "BarSeries",
    "BarSet",
    "LineSeries",
    "SplineSeries",
    "ScatterSeries",
    "AreaSeries",
    "PieSeries",
    "PieSlice",
];

/// Whether `name` is a signal handler such as `onClicked`, whose body is not a binding.
fn is_handler(name: &str) -> bool {
    let last = name.rsplit('.').next().unwrap_or(name);
    last.len() > 2
        && last.starts_with("on")
        && last[2..].starts_with(|c: char| c.is_ascii_uppercase())
}
