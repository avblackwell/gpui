//! Qt Quick Controls metrics: the size each control takes when nothing sets it, as the
//! Basic style lays it out. Text-bearing controls grow with their text.

use crate::Vec2;

/// The Basic style's padding, spacing and indicator size.
pub const PADDING: f64 = 6.;
pub const SPACING: f64 = 6.;
pub const INDICATOR: f64 = 28.;
pub const SWITCH_WIDTH: f64 = 56.;

/// Whether the control shows its `text` and grows with it.
pub fn has_text(type_name: &str) -> bool {
    matches!(
        type_name,
        "Button"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "DelayButton"
            | "RoundButton"
            | "ToolButton"
            | "TabButton"
            | "ItemDelegate"
            | "MenuItem"
            | "CheckDelegate"
            | "RadioDelegate"
            | "SwitchDelegate"
            | "SwipeDelegate"
            | "ToolTip"
    )
}

/// The control's implicit size, given its text's width, or `None` for a type that is
/// not a control (or sizes from its contents, like the containers).
pub fn implicit_size(type_name: &str, text: f64) -> Option<Vec2> {
    let v = |x: f64, y: f64| Some(Vec2 { x, y });
    let pad = 2. * PADDING;
    match type_name {
        "Button" | "DelayButton" => v((text + pad).max(100.), 40.),
        "ToolButton" | "TabButton" => v((text + pad).max(40.), 40.),
        "RoundButton" => v((text + pad).max(40.), 40.),
        "CheckBox" | "RadioButton" => v(pad + INDICATOR + SPACING + text, 40.),
        "Switch" => v(pad + SWITCH_WIDTH + SPACING + text, 40.),
        "ItemDelegate" | "SwipeDelegate" | "MenuItem" => v((text + 24.).max(100.), 40.),
        "CheckDelegate" | "RadioDelegate" => v((text + 24. + 12. + INDICATOR).max(100.), 52.),
        "SwitchDelegate" => v((text + 24. + 12. + SWITCH_WIDTH).max(100.), 52.),
        "Slider" | "RangeSlider" => v(200., 40.),
        "Dial" => v(184., 184.),
        "SpinBox" | "ComboBox" => v(140., 40.),
        "Tumbler" => v(60., 200.),
        "ProgressBar" => v(200., 6.),
        "BusyIndicator" => v(60., 60.),
        "PageIndicator" => v(48., 20.),
        "ToolSeparator" => v(13., 34.),
        "ToolBar" => v(0., 40.),
        "ToolTip" => v(text + 12., 30.),
        "TextArea" => v(200., 40.),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_grow_with_their_text() {
        // As Qt's Basic style reports for an empty Check Box and Switch.
        assert_eq!(implicit_size("CheckBox", 0.).unwrap().x, 46.);
        assert_eq!(implicit_size("Switch", 0.).unwrap().x, 74.);
        assert_eq!(implicit_size("Button", 20.).unwrap().x, 100.);
        assert_eq!(implicit_size("Button", 120.).unwrap().x, 132.);
        assert_eq!(implicit_size("Dial", 0.), Some(Vec2 { x: 184., y: 184. }));
        assert!(implicit_size("Rectangle", 0.).is_none());
    }
}

/// Popups, which a file can have as its root but which are hidden until opened anywhere
/// else, so there they are kept as code.
pub fn is_popup(type_name: &str) -> bool {
    matches!(
        type_name.rsplit('.').next(),
        Some("Popup" | "Dialog" | "Menu" | "Drawer" | "ToolTip")
    )
}
