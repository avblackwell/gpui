//! Colors and sizes shared by every panel. Loosely follows Qt Design Studio's dark theme.

use gpui::{px, rgb, Hsla, Pixels};

pub fn app_bg() -> Hsla {
    rgb(0x1f1f1f).into()
}
pub fn panel_bg() -> Hsla {
    rgb(0x262626).into()
}
pub fn header_bg() -> Hsla {
    rgb(0x2e2e2e).into()
}
pub fn canvas_bg() -> Hsla {
    rgb(0x3a3a3a).into()
}
pub fn border() -> Hsla {
    rgb(0x111111).into()
}
pub fn text() -> Hsla {
    rgb(0xdcdcdc).into()
}
pub fn text_muted() -> Hsla {
    rgb(0x8c8c8c).into()
}
pub fn accent() -> Hsla {
    rgb(0x2d9cdb).into()
}
pub fn selection() -> Hsla {
    rgb(0x1d4f6e).into()
}
/// Values a state inherits from the state it extends.
pub fn inherited() -> Hsla {
    rgb(0x7fb8d8).into()
}
/// Transition bars.
pub fn bar() -> Hsla {
    rgb(0x3f7f3f).into()
}
pub fn bar_selected() -> Hsla {
    rgb(0x5fbf5f).into()
}
pub fn default_marker() -> Hsla {
    rgb(0xf2c14e).into()
}
/// The playhead and record mode.
pub fn recording() -> Hsla {
    rgb(0xe04848).into()
}
/// Properties a timeline animates.
pub fn animated() -> Hsla {
    rgb(0xf2a65a).into()
}
pub fn field_bg() -> Hsla {
    rgb(0x1a1a1a).into()
}

pub const TOOLBAR_HEIGHT: Pixels = px(36.);
pub const STATUS_BAR_HEIGHT: Pixels = px(22.);
pub const PANEL_HEADER_HEIGHT: Pixels = px(26.);
pub const ROW_HEIGHT: Pixels = px(22.);
pub const NAVIGATOR_WIDTH: Pixels = px(260.);
pub const PROPERTIES_WIDTH: Pixels = px(300.);
pub const TIMELINE_HEIGHT: Pixels = px(240.);
