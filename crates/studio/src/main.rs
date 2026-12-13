//! Entry point: opens the editor window.

mod panels;
mod theme;
mod workspace;

use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};

use workspace::Workspace;

fn main() {
    env_logger::init();
    gpui_platform::application().run(|cx: &mut App| {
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
            |_, cx| cx.new(Workspace::new),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
