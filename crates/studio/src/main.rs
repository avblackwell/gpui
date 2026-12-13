//! Entry point: opens the editor window.

mod actions;
mod annotation_editor;
mod assets;
mod assistant;
mod blur_paint;
mod bridge_import;
mod clipboard;
mod code;
mod color_picker;
mod commands;
mod component_commands;
mod controls_paint;
mod debugger;
mod design_tokens;
mod dock;
mod document;
mod easing_editor;
mod effect_composer;
mod files;
mod gradient_editor;
mod graph;
mod handoff;
mod help;
mod image_paint;
mod layout_commands;
mod list_model_editor;
mod logic_commands;
mod menu_bar;
mod navigator_commands;
mod new_dialog;
mod news;
mod output;
mod panels;
mod placeholder;
mod preferences;
mod profiler;
mod recent;
mod render;
mod rotated_paint;
mod run;
mod scripts;
mod selection;
mod settings;
mod shape_paint;
mod simulation;
mod snap;
mod state_commands;
mod templates;
mod text_field;
mod theme;
mod timeline_commands;
mod token_import;
mod tour;
mod translations;
mod welcome;
mod workspace;

use gpui::{
    prelude::*, px, size, App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions,
};

use workspace::Workspace;

fn main() {
    env_logger::init();
    // `studio path/to/file.qml` opens that file.
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    gpui_platform::application().run(|cx: &mut App| {
        actions::bind_keys(cx);
        #[cfg(target_os = "macos")]
        cx.set_menus(menu_bar::system_menus());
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
                let workspace = cx.new(|cx| Workspace::new(path, window, cx));
                // Focus the workspace so its key bindings (undo, redo, delete) work at once.
                window.focus(&workspace.focus_handle(cx), cx);
                workspace
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
