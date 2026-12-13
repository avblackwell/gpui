//! Entry point: opens the editor window.

#![cfg_attr(target_family = "wasm", no_main)]
// The browser build leaves the desktop-only paths (HTTP, Qt processes) unused.
#![cfg_attr(target_family = "wasm", allow(dead_code, unused_imports))]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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
mod platform;
mod play;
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
#[cfg(target_family = "wasm")]
mod web_files;
mod welcome;
mod workspace;

use gpui::{
    prelude::*, px, size, App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions,
};

use workspace::Workspace;

#[cfg(not(target_family = "wasm"))]
fn main() {
    env_logger::init();
    // `studio path/to/file.qml` opens that file.
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    run(gpui_platform::application(), path);
}

/// The browser build's entry point: the page's script calls it once the module loads.
#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    run(gpui_platform::single_threaded_web(), None);
}

fn run(app: gpui::Application, path: Option<std::path::PathBuf>) {
    app.run(move |cx: &mut App| {
        // The browser has no system fonts GPUI can read, so the UI fonts ship with the build.
        #[cfg(target_family = "wasm")]
        cx.text_system()
            .add_fonts(vec![
                std::borrow::Cow::Borrowed(include_bytes!("../web/fonts/IBMPlexSans-Regular.ttf")),
                std::borrow::Cow::Borrowed(include_bytes!("../web/fonts/IBMPlexSans-SemiBold.ttf")),
                // The arrows, shapes and check marks the UI draws, which Plex lacks.
                std::borrow::Cow::Borrowed(include_bytes!("../web/fonts/DejaVuSans-Symbols.ttf")),
            ])
            .expect("load the bundled UI font");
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
                // In the browser, reopen the file from the last visit and keep it saved.
                #[cfg(target_family = "wasm")]
                web_files::restore_and_autosave(workspace.read(cx).document().clone(), cx);
                workspace
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
