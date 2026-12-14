//! A window's worth of running design: [`PlayerView`] draws a `.qml` file filling its
//! window, as Qt's `qml` tool does, and passes the pointer, wheel and keys to it. The
//! desktop player, the browser player and Design Studio's Run and Live Preview windows
//! show one.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, Context, FocusHandle, Focusable, MouseButton, Pixels, Point, Rgba,
    ScrollEvent, Task, Window,
};
use scene::{Evaluator, PropValue, SceneDocument};

use crate::play::{self, Play};
use crate::render::{GpuiMeasure, ItemBox, SceneRenderer};

/// Where what the design prints goes.
pub type Messages = Box<dyn Fn(String)>;

/// A design running in a view of its own.
pub struct PlayerView {
    doc: SceneDocument,
    dir: Option<PathBuf>,
    play: Play,
    boxes: Vec<ItemBox>,
    /// The view's top left corner in the window, from the last frame.
    origin: Rc<Cell<Point<Pixels>>>,
    focus: FocusHandle,
    ticker: Option<Task<()>>,
    messages: Option<Messages>,
}

/// The file a path opens: a `.qmlproject` runs its `mainFile` (else its `mainUiFile`), and
/// anything else runs itself.
pub fn main_file(path: &Path) -> Option<PathBuf> {
    if path.extension().is_none_or(|e| e != "qmlproject") {
        return Some(path.to_path_buf());
    }
    let text = scene::files::read_to_string(path).ok()?;
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let rest = line
                .trim()
                .strip_prefix(key)?
                .trim_start()
                .strip_prefix(':')?;
            Some(rest.trim().trim_matches('"').to_string())
        })
    };
    let relative = value("mainFile").or_else(|| value("mainUiFile"))?;
    Some(path.parent()?.join(relative))
}

/// Reads the design at `path` (a `.qml` file or a `.qmlproject`), with the components in
/// its folder and the modules it imports.
pub fn load(path: &Path) -> Result<SceneDocument, String> {
    let file = main_file(path).ok_or_else(|| format!("{} names no main file", path.display()))?;
    load_file(&file)
}

/// Opens what a path names: a bundle (see [`crate::bundle`]), a `.qmlproject` or a `.qml`
/// file. The design and the folder of its file.
pub fn open(path: &Path) -> Result<(SceneDocument, Option<PathBuf>), String> {
    let file = if path
        .extension()
        .is_some_and(|e| e == crate::bundle::EXTENSION)
    {
        let bytes = scene::files::read(path)
            .map_err(|err| format!("Could not read {}: {err}", path.display()))?;
        crate::bundle::open(&bytes)?
    } else {
        main_file(path).ok_or_else(|| format!("{} names no main file", path.display()))?
    };
    let doc = load_file(&file)?;
    Ok((doc, file.parent().map(Path::to_path_buf)))
}

fn load_file(file: &Path) -> Result<SceneDocument, String> {
    let text = scene::files::read_to_string(file)
        .map_err(|err| format!("Could not read {}: {err}", file.display()))?;
    let types = scene::components::file_types(file, &scene::TypeRegistry::builtin());
    let loaded = SceneDocument::from_qml_with_types(&text, std::sync::Arc::new(types))
        .map_err(|err| format!("Could not open {}: {err}", file.display()))?;
    Ok(loaded.document)
}

impl PlayerView {
    /// Starts `doc`, whose file is in `dir`.
    pub fn new(doc: SceneDocument, dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let play = Play::new(&doc, dir.as_deref());
        let mut view = Self {
            doc,
            dir,
            play,
            boxes: Vec::new(),
            origin: Rc::default(),
            focus: cx.focus_handle(),
            ticker: None,
            messages: None,
        };
        view.start_clock(cx);
        view
    }

    /// Sends what the design prints to `messages`, starting with what it printed so far.
    pub fn on_messages(&mut self, messages: Messages) {
        self.messages = Some(messages);
        self.flush();
    }

    /// Runs `doc` afresh in place of the design running now, as Live Preview does after
    /// an edit. Nothing happens if it is the same design.
    pub fn restart(&mut self, doc: SceneDocument, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        if !self.play.is_stale(&doc) && dir == self.dir {
            return;
        }
        self.play = Play::new(&doc, dir.as_deref());
        self.doc = doc;
        self.dir = dir;
        self.start_clock(cx);
        self.flush();
        cx.notify();
    }

    /// The design that is running.
    pub fn play(&self) -> &Play {
        &self.play
    }

    fn start_clock(&mut self, cx: &mut Context<Self>) {
        if !self.play.runtime.needs_clock() {
            self.ticker = None;
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            const FRAME: web_time::Duration = web_time::Duration::from_millis(16);
            let mut last = web_time::Instant::now();
            loop {
                cx.background_executor().timer(FRAME).await;
                let now = web_time::Instant::now();
                // At least a frame, so a slow clock still moves on, and at most a second,
                // so a stall does not fire a burst.
                let ms = (now.duration_since(last).as_secs_f64() * 1000.)
                    .clamp(FRAME.as_secs_f64() * 1000., 1000.);
                last = now;
                let alive = this.update(cx, |view, cx| {
                    view.play.runtime.advance(ms);
                    view.flush();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    fn flush(&mut self) {
        let lines = self.play.messages();
        if let Some(sink) = &self.messages {
            for line in lines {
                sink(line);
            }
        }
    }

    fn to_scene(&self, position: Point<Pixels>) -> (f64, f64) {
        let origin = self.origin.get();
        (
            f64::from(f32::from(position.x - origin.x)),
            f64::from(f32::from(position.y - origin.y)),
        )
    }

    fn after_input(&mut self, cx: &mut Context<Self>) {
        self.flush();
        cx.notify();
    }
}

impl Focusable for PlayerView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
            base_dir: self.dir.clone(),
        };
        let viewport = window.viewport_size();
        let (w, h) = (
            f64::from(f32::from(viewport.width)),
            f64::from(f32::from(viewport.height)),
        );
        let root = self.doc.root();
        let timeline = self
            .play
            .runtime
            .timeline()
            .map_or((None, 0.), |(t, frame)| (Some(t), frame));
        let doc = self.play.document();
        let eval = Evaluator::with_measure(&doc, self.play.runtime.state(), &measure)
            .with_timeline(timeline.0, timeline.1);
        // The root fills the window, as Qt's `qml` tool sizes it to its view.
        let eval = self
            .play
            .apply(eval)
            .with_override(root, "width", PropValue::Number(w))
            .with_override(root, "height", PropValue::Number(h));
        let mut renderer = SceneRenderer {
            eval: &eval,
            base_dir: self.dir.clone(),
            boxes: Vec::new(),
            scale: 1.,
            hidden: Default::default(),
            bare: Default::default(),
            force_visible: None,
        };
        let scene = renderer.render_root();
        self.boxes = renderer.boxes;
        let overlay = play::overlay(&mut self.play, &eval, &measure, &self.boxes, 1.);
        let origin = self.origin.clone();
        div()
            .id("player")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 1.,
            })
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(scene)
            .children(overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&view.focus, cx);
                    let point = view.to_scene(event.position);
                    view.play
                        .pointer_down(&view.play.document(), &view.boxes, point);
                    view.after_input(cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseUpEvent, _, cx| {
                    let point = view.to_scene(event.position);
                    view.play
                        .pointer_up(&view.play.document(), &view.boxes, point);
                    view.after_input(cx);
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &gpui::MouseMoveEvent, _, cx| {
                let point = view.to_scene(event.position);
                view.play
                    .pointer_move(&view.play.document(), &view.boxes, point);
                view.after_input(cx);
            }))
            .on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.));
                let delta = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
                let point = view.to_scene(event.position);
                if view
                    .play
                    .scroll(&view.play.document(), &view.boxes, point, delta)
                {
                    view.after_input(cx);
                }
            }))
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, _, cx| {
                view.play
                    .keystroke(&view.play.document(), &event.keystroke, true);
                view.after_input(cx);
            }))
            .on_key_up(cx.listener(|view, event: &gpui::KeyUpEvent, _, cx| {
                view.play
                    .keystroke(&view.play.document(), &event.keystroke, false);
                view.after_input(cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext};

    use super::*;

    #[gpui::test]
    fn a_bundled_design_runs_in_its_own_view(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Badge.qml"),
            "import QtQuick\nRectangle { width: 40; height: 40; color: \"red\" }\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("Main.qml"),
            r#"import QtQuick

Rectangle {
    id: root
    width: 300
    height: 200
    property int clicks: 0

    Badge { id: badge }

    MouseArea {
        id: area
        anchors.fill: parent
        onClicked: root.clicks += 1
    }
}
"#,
        )
        .unwrap();
        let (main, files) = crate::bundle::collect(&dir.path().join("Main.qml")).unwrap();
        let bundle = dir.path().join("out.qmlbundle");
        std::fs::write(&bundle, crate::bundle::write(&main, &files)).unwrap();
        drop(files);

        let (doc, folder) = open(&bundle).unwrap();
        assert_eq!(folder.as_deref(), Some(Path::new(crate::bundle::ROOT)));
        assert!(doc.find_by_name("badge").is_some());
        let root = doc.root();
        let (view, cx) = cx.add_window_view(|_, cx| PlayerView::new(doc, folder, cx));
        cx.run_until_parked();
        let at = gpui::point(px(150.), px(100.));
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.play().runtime.value(root, "clicks"),
                scene::Value::Number(1.)
            );
        });
    }
}

#[cfg(test)]
mod popup_view_tests {
    use gpui::{Modifiers, TestAppContext};

    use super::*;

    #[gpui::test]
    fn an_opened_dialog_is_drawn_and_a_press_outside_closes_a_menu(cx: &mut TestAppContext) {
        let doc = SceneDocument::from_qml(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 300

    MouseArea { anchors.fill: parent; onClicked: menu.popup() }

    Dialog {
        id: dialog
        anchors.centerIn: parent
        width: 200
        height: 100
        title: "Hello"
    }

    Menu {
        id: menu
        MenuItem { text: "Copy" }
        MenuItem { text: "Paste" }
    }
}
"#,
        )
        .unwrap()
        .document;
        let (view, cx) = cx.add_window_view(|_, cx| PlayerView::new(doc, None, cx));
        cx.run_until_parked();
        let ids = view.read_with(cx, |view, _| {
            let doc = view.play().document();
            (
                doc.find_by_name("dialog").unwrap().id,
                doc.find_by_name("menu").unwrap().id,
            )
        });
        let boxes = |cx: &mut gpui::VisualTestContext, id| {
            view.read_with(cx, |view, _| {
                view.boxes.iter().find(|b| b.id == id).copied()
            })
        };
        assert!(boxes(cx, ids.0).is_none(), "hidden until opened");
        view.update(cx, |view, cx| {
            view.play.runtime.invoke(ids.0, "open");
            cx.notify();
        });
        cx.run_until_parked();
        let shown = boxes(cx, ids.0).expect("drawn once open");
        assert_eq!((shown.rect.size.x, shown.rect.size.y), (200., 100.));
        view.update(cx, |view, cx| {
            view.play.runtime.invoke(ids.0, "close");
            cx.notify();
        });
        // A click opens the menu where it was; a press elsewhere closes it.
        let at = gpui::point(px(50.), px(60.));
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        let menu = boxes(cx, ids.1).expect("the menu is drawn");
        assert_eq!((menu.rect.origin.x, menu.rect.origin.y), (50., 60.));
        assert!(menu.rect.size.x > 0. && menu.rect.size.y > 0., "{menu:?}");
        let away = gpui::point(px(350.), px(280.));
        cx.simulate_mouse_down(away, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(away, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert!(boxes(cx, ids.1).is_none(), "closed");
    }
}
