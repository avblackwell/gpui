//! Run and Live Preview's window: the design running in the Design Player's view, with
//! no Qt. What it prints goes to the Output view.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    prelude::*, px, size, App, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowHandle,
    WindowOptions,
};
use player::view::PlayerView;
use scene::{Evaluator, SceneDocument};

/// A window running a design, while it is open.
#[derive(Default)]
pub struct PlayerWindow {
    handle: Rc<RefCell<Option<WindowHandle<PlayerView>>>>,
    /// Whether the window is being opened.
    opening: Rc<Cell<bool>>,
}

impl PlayerWindow {
    /// Whether the window is open: the user may have closed it.
    pub fn is_open(&mut self, cx: &mut App) -> bool {
        if self.opening.get() {
            return true;
        }
        let handle = *self.handle.borrow();
        let open = handle.is_some_and(|handle| handle.update(cx, |_, _, _| ()).is_ok());
        if !open {
            self.handle.replace(None);
        }
        open
    }

    /// Closes the window.
    pub fn close(&mut self, cx: &mut App) {
        let handle = self.handle.borrow_mut().take();
        if let Some(handle) = handle {
            handle
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
    }

    /// Runs `doc`, whose file is in `dir`: in the open window, starting it afresh if the
    /// design changed, or in a new window titled `title`.
    pub fn show(
        &mut self,
        title: &str,
        doc: SceneDocument,
        dir: Option<PathBuf>,
        sink: Option<crate::output::Sink>,
        cx: &mut App,
    ) -> Result<(), String> {
        if cfg!(target_family = "wasm") {
            return Err(
                "The browser version runs one window: use ▶ Play on the 2D view instead.".into(),
            );
        }
        if self.opening.get() {
            return Ok(());
        }
        let handle = *self.handle.borrow();
        if let Some(handle) = handle {
            let (doc, dir) = (doc.clone(), dir.clone());
            if handle
                .update(cx, |view, _, cx| view.restart(doc, dir, cx))
                .is_ok()
            {
                return Ok(());
            }
        }
        let root = doc.root();
        let wanted = Evaluator::new(&doc, None)
            .with_default_root_size()
            .geometry(root)
            .size;
        let (w, h) = if wanted.x >= 1. && wanted.y >= 1. {
            (wanted.x.min(2400.), wanted.y.min(1600.))
        } else {
            (640., 480.)
        };
        let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.to_string().into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| {
                    let mut view = PlayerView::new(doc, dir, cx);
                    if let Some(sink) = sink {
                        view.on_messages(Box::new(move |text| {
                            sink.lock().unwrap().push(crate::output::Line {
                                source: crate::output::Source::Preview,
                                error: text.starts_with("error:"),
                                text,
                            });
                        }));
                    }
                    view
                });
                window.focus(&view.focus_handle(cx), cx);
                view
            },
        );
        self.opening.set(true);
        let (handle, flag) = (self.handle.clone(), self.opening.clone());
        cx.spawn(async move |_| {
            let opened = opening.await;
            flag.set(false);
            match opened {
                Ok(window) => *handle.borrow_mut() = Some(window),
                Err(err) => log::error!("Could not open the player window: {err}"),
            }
        })
        .detach();
        Ok(())
    }

    /// The running design's view, for tests.
    #[cfg(test)]
    pub fn handle(&self) -> Option<WindowHandle<PlayerView>> {
        *self.handle.borrow()
    }
}
