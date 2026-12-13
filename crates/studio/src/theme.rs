//! Colors and sizes shared by every panel: Qt Design Studio's dark theme, or a light one.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{px, rgb, Hsla, Pixels};

static LIGHT: AtomicBool = AtomicBool::new(false);

/// Switches every panel between the dark and the light palette.
pub fn set_light(light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// The dark or the light color, by the current theme.
fn pick(dark: u32, light: u32) -> Hsla {
    rgb(if is_light() { light } else { dark }).into()
}

pub fn app_bg() -> Hsla {
    pick(0x1f1f1f, 0xececec)
}
pub fn panel_bg() -> Hsla {
    pick(0x262626, 0xf7f7f7)
}
pub fn header_bg() -> Hsla {
    pick(0x2e2e2e, 0xe4e4e4)
}
pub fn canvas_bg() -> Hsla {
    pick(0x3a3a3a, 0xd4d4d4)
}
pub fn border() -> Hsla {
    pick(0x111111, 0xc4c4c4)
}
pub fn text() -> Hsla {
    pick(0xdcdcdc, 0x1e1e1e)
}
pub fn text_muted() -> Hsla {
    pick(0x8c8c8c, 0x6a6a6a)
}
pub fn accent() -> Hsla {
    pick(0x2d9cdb, 0x1a7fc1)
}
pub fn selection() -> Hsla {
    pick(0x1d4f6e, 0xc7def0)
}
/// Values a state inherits from the state it extends.
pub fn inherited() -> Hsla {
    pick(0x7fb8d8, 0x2f7fad)
}
/// Transition bars.
pub fn bar() -> Hsla {
    pick(0x3f7f3f, 0x5aa05a)
}
pub fn bar_selected() -> Hsla {
    pick(0x5fbf5f, 0x3f8f3f)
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
    pick(0x1a1a1a, 0xffffff)
}

pub const TOOLBAR_HEIGHT: Pixels = px(36.);
pub const STATUS_BAR_HEIGHT: Pixels = px(22.);
pub const PANEL_HEADER_HEIGHT: Pixels = px(26.);
pub const ROW_HEIGHT: Pixels = px(22.);
