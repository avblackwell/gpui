//! The Design Player: runs a Qt Quick design with no Qt, in a window of its own.
//!
//! `design-player path/to/Main.qml` (or a `.qmlproject`, or a `.qmlbundle` that Design
//! Studio exported). In the browser it runs the bundle the page names with
//! `?design=url`, else `design.qmlbundle` beside the page.

#![cfg_attr(target_family = "wasm", no_main)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use gpui::{
    prelude::*, px, size, App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions,
};
use player::view::PlayerView;
use scene::{Evaluator, SceneDocument};

#[cfg(not(target_family = "wasm"))]
fn main() {
    env_logger::init();
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: design-player <file.qml | project.qmlproject | design.qmlbundle>");
        std::process::exit(2);
    };
    let (doc, dir) = match player::view::open(&path) {
        Ok(opened) => opened,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    gpui_platform::application().run(move |cx: &mut App| {
        show(doc, dir, title, cx);
        cx.activate(true);
    });
}

/// The browser's entry point: the page's script calls it once the module loads.
#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    gpui_platform::single_threaded_web().run(|cx: &mut App| {
        cx.text_system()
            .add_fonts(vec![
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../../studio/web/fonts/IBMPlexSans-Regular.ttf"
                )),
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../../studio/web/fonts/IBMPlexSans-SemiBold.ttf"
                )),
                std::borrow::Cow::Borrowed(include_bytes!(
                    "../../studio/web/fonts/DejaVuSans-Symbols.ttf"
                )),
            ])
            .expect("load the bundled font");
        cx.spawn(async move |cx| {
            let opened = web::fetch_design().await.and_then(|bytes| {
                let main = player::bundle::open(&bytes)?;
                player::view::open(&main)
            });
            match opened {
                Ok((doc, dir)) => {
                    cx.update(|cx| show(doc, dir, "Design Player".into(), cx));
                }
                Err(err) => web::status(&format!("The design could not start: {err}")),
            }
        })
        .detach();
    });
}

/// Opens a window running `doc`, at the size its root asks for.
fn show(doc: SceneDocument, dir: Option<PathBuf>, title: String, cx: &mut App) {
    let root = doc.root();
    let wanted = Evaluator::new(&doc, None)
        .with_default_root_size()
        .geometry(root)
        .size;
    let (w, h) = if wanted.x >= 1. && wanted.y >= 1. {
        (wanted.x, wanted.y)
    } else {
        (640., 480.)
    };
    let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| {
            let view = cx.new(|cx| {
                let mut view = PlayerView::new(doc, dir, cx);
                view.on_messages(Box::new(|line| {
                    if line.starts_with("error:") {
                        log::error!("{line}");
                    } else {
                        log::info!("{line}");
                    }
                }));
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        },
    )
    .detach_and_log_err(cx);
}

#[cfg(target_family = "wasm")]
mod web {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    /// Shows `text` in the page's status line.
    pub fn status(text: &str) {
        let element = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("status"));
        if let Some(element) = element {
            element.set_text_content(Some(text));
        }
    }

    /// The bundle the page's `?design=` names, else `design.qmlbundle` beside the page.
    pub async fn fetch_design() -> Result<Vec<u8>, String> {
        let window = web_sys::window().ok_or("no window")?;
        let search = window.location().search().unwrap_or_default();
        let url = web_sys::UrlSearchParams::new_with_str(&search)
            .ok()
            .and_then(|params| params.get("design"))
            .unwrap_or_else(|| "design.qmlbundle".into());
        let response = JsFuture::from(window.fetch_with_str(&url))
            .await
            .map_err(|_| format!("could not fetch {url}"))?;
        let response: web_sys::Response = response.dyn_into().map_err(|_| "no response")?;
        if !response.ok() {
            return Err(format!("{url}: HTTP {}", response.status()));
        }
        let buffer = JsFuture::from(response.array_buffer().map_err(|_| "no body")?)
            .await
            .map_err(|_| format!("could not read {url}"))?;
        Ok(js_sys::Uint8Array::new(&buffer).to_vec())
    }
}
