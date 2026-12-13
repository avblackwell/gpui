//! The UI tour Welcome offers: a few steps that each point at a part of the window, with
//! a line on what it is for. The rest of the window is dimmed around the part shown.

use gpui::{div, prelude::*, px, Bounds, FontWeight, Pixels, Size};

use crate::dock::layout::ViewId;
use crate::theme;

/// What a step points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Toolbar,
    View(ViewId),
}

pub struct Step {
    pub target: Target,
    pub title: &'static str,
    pub text: &'static str,
}

pub const STEPS: [Step; 9] = [
    Step {
        target: Target::Toolbar,
        title: "Toolbar",
        text: "Switch between Welcome and Design, open files, undo and redo, add items, run a Live Preview of the open file and pick a workspace layout.",
    },
    Step {
        target: Target::View(ViewId::Canvas),
        title: "2D",
        text: "Design the screen: select, move, resize and rotate items, zoom, and snap to the items around them.",
    },
    Step {
        target: Target::View(ViewId::Navigator),
        title: "Navigator",
        text: "Every item of the open file as a tree. Select, rename, reorder, hide and lock items here.",
    },
    Step {
        target: Target::View(ViewId::Components),
        title: "Components",
        text: "Drag components onto the 2D view or the Navigator. Your own components are listed under My Components; add modules at the bottom.",
    },
    Step {
        target: Target::View(ViewId::Properties),
        title: "Properties",
        text: "Edit the selected item's values, or bind them to other items, design tokens or data.",
    },
    Step {
        target: Target::View(ViewId::States),
        title: "States",
        text: "Make the variants of a screen, such as pressed or disabled. Changes made while a state is picked belong to it.",
    },
    Step {
        target: Target::View(ViewId::Timeline),
        title: "Timeline",
        text: "Animate properties with keyframes, and edit their curves in the Curves view.",
    },
    Step {
        target: Target::View(ViewId::Connections),
        title: "Connections",
        text: "Connect signals to actions, add bindings and custom properties, without writing code.",
    },
    Step {
        target: Target::View(ViewId::Code),
        title: "Code",
        text: "The QML of the open file. It stays in step with the design both ways.",
    },
];

/// The step's view, which must be shown before the step can point at it.
pub fn view(step: usize) -> Option<ViewId> {
    match STEPS.get(step)?.target {
        Target::View(view) => Some(view),
        Target::Toolbar => None,
    }
}

const CARD_WIDTH: f32 = 300.;
const CARD_HEIGHT: f32 = 150.;
const GAP: f32 = 12.;

/// Where the step's card goes: beside the target where there is room (right, left, below,
/// above, in that order), else over its middle; always inside the window.
pub fn card_origin(target: Bounds<Pixels>, window: Size<Pixels>) -> (f32, f32) {
    let (x, y, w, h) = (
        f32::from(target.origin.x),
        f32::from(target.origin.y),
        f32::from(target.size.width),
        f32::from(target.size.height),
    );
    let (ww, wh) = (f32::from(window.width), f32::from(window.height));
    let clamp_x = |v: f32| v.clamp(GAP, (ww - CARD_WIDTH - GAP).max(GAP));
    let clamp_y = |v: f32| v.clamp(GAP, (wh - CARD_HEIGHT - GAP).max(GAP));
    if x + w + GAP + CARD_WIDTH <= ww {
        (x + w + GAP, clamp_y(y + GAP))
    } else if x - GAP - CARD_WIDTH >= 0. {
        (x - GAP - CARD_WIDTH, clamp_y(y + GAP))
    } else if y + h + GAP + CARD_HEIGHT <= wh {
        (clamp_x(x + GAP), y + h + GAP)
    } else if y - GAP - CARD_HEIGHT >= 0. {
        (clamp_x(x + GAP), y - GAP - CARD_HEIGHT)
    } else {
        (
            clamp_x(x + (w - CARD_WIDTH) / 2.),
            clamp_y(y + (h - CARD_HEIGHT) / 2.),
        )
    }
}

/// The overlay for `step` pointing at `target`: the window dimmed around it, an outline,
/// and a card with the step's text. `controls` holds the Back, Next and Close buttons.
pub fn overlay(
    step: usize,
    target: Bounds<Pixels>,
    window: Size<Pixels>,
    controls: gpui::AnyElement,
) -> gpui::AnyElement {
    let Some(info) = STEPS.get(step) else {
        return div().into_any_element();
    };
    let scrim = || div().absolute().bg(gpui::rgba(0x0000_00a0));
    let (x, y, w, h) = (
        target.origin.x,
        target.origin.y,
        target.size.width,
        target.size.height,
    );
    let (cx, cy) = card_origin(target, window);
    div()
        .id("ui-tour")
        .debug_selector(|| "ui-tour".into())
        .absolute()
        .inset_0()
        // Clicks do not reach the window under the tour.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(scrim().left_0().top_0().w(window.width).h(y))
        .child(scrim().left_0().top(y + h).w(window.width).bottom_0())
        .child(scrim().left_0().top(y).w(x).h(h))
        .child(scrim().left(x + w).top(y).right_0().h(h))
        .child(
            div()
                .absolute()
                .left(x)
                .top(y)
                .w(w)
                .h(h)
                .border_2()
                .border_color(theme::accent()),
        )
        .child(
            div()
                .absolute()
                .left(px(cx))
                .top(px(cy))
                .w(px(CARD_WIDTH))
                .min_h(px(CARD_HEIGHT))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme::accent())
                .bg(theme::panel_bg())
                .text_xs()
                .text_color(theme::text())
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(info.title),
                        )
                        .child(div().text_color(theme::text_muted()).child(format!(
                            "{} of {}",
                            step + 1,
                            STEPS.len()
                        ))),
                )
                .child(div().flex_1().child(info.text))
                .child(controls),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn cards_sit_beside_their_target_inside_the_window() {
        let window = size(px(1400.), px(900.));
        let bounds = |x: f32, y: f32, w: f32, h: f32| Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        };
        // Room on the right.
        assert_eq!(
            card_origin(bounds(0., 60., 260., 400.), window),
            (272., 72.)
        );
        // None on the right: on the left.
        assert_eq!(
            card_origin(bounds(1100., 60., 300., 400.), window),
            (788., 72.)
        );
        // The full-width toolbar: below it.
        assert_eq!(card_origin(bounds(0., 24., 1400., 36.), window), (12., 72.));
        // A full-window target: over its middle.
        assert_eq!(
            card_origin(bounds(0., 0., 1400., 900.), window),
            (550., 375.)
        );
        // Low in the window: kept inside it.
        assert_eq!(
            card_origin(bounds(0., 850., 260., 50.), window),
            (272., 738.)
        );
    }
}
