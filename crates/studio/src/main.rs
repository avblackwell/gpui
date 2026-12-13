//! Entry point: opens the editor window.

mod actions;
mod commands;
mod document;
mod panels;
mod selection;
mod text_field;
mod theme;
mod workspace;

use gpui::{
    prelude::*, px, size, App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions,
};

use workspace::Workspace;

fn main() {
    env_logger::init();
    gpui_platform::application().run(|cx: &mut App| {
        actions::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Design Studio".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let workspace = cx.new(Workspace::new);
                // Focus the workspace so its key bindings (undo, redo, delete) work at once.
                window.focus(&workspace.focus_handle(cx), cx);
                workspace
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
