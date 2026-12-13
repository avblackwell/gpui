//! The docked panels of the editor, plus shared helpers.

pub mod assets;
pub mod assistant;
pub mod canvas;
pub mod components;
pub mod connections;
pub mod curves;
pub mod debugger;
pub mod effect_composer;
pub mod files;
pub mod issues;
pub mod navigator;
pub mod output;
pub mod performance;
pub mod properties;
pub mod states;
pub mod timeline;
pub mod tokens;
pub mod transitions;
pub mod translations;

use gpui::{div, prelude::*, Div, FontWeight, SharedString};

use crate::theme;

/// The title strip at the top of each panel.
pub fn panel_header(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(theme::PANEL_HEADER_HEIGHT)
        .px_2()
        .bg(theme::header_bg())
        .border_b_1()
        .border_color(theme::border())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(title.into())
}

/// While mounted, forwards every mouse move and the left button's release anywhere in the
/// window to `entity`, so a drag keeps tracking after the pointer leaves the panel.
/// Render it only while a drag is in progress.
pub fn track_drag<V: 'static>(
    entity: gpui::Entity<V>,
    on_move: fn(&mut V, gpui::Point<gpui::Pixels>, &mut gpui::Window, &mut gpui::Context<V>),
    on_up: fn(&mut V, &mut gpui::Window, &mut gpui::Context<V>),
) -> impl IntoElement {
    use gpui::{canvas, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent};
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let target = entity.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    target.update(cx, |view, cx| on_move(view, event.position, window, cx));
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    entity.update(cx, |view, cx| on_up(view, window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// A small clickable label for panel headers and the toolbar.
pub fn small_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py(gpui::px(2.))
        .rounded_sm()
        .text_xs()
        .bg(theme::header_bg())
        .text_color(if enabled {
            theme::text()
        } else {
            theme::text_muted()
        })
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(theme::selection()))
        })
        .child(label.into())
}
