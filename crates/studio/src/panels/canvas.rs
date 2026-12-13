//! 2D canvas: the design surface. Draws the scene as QtQuick would (see [`crate::render`]),
//! selects by clicking and moves the selection by dragging. The selected item shows
//! markers: drag one to resize (Alt from the center, Shift keeping the aspect ratio), or
//! drag just outside a corner to rotate (Shift snaps to 5°, Alt to 45°). Moves and
//! resizes snap to the parent and siblings and show the lines they snap to.
//!
//! The header zooms (buttons, a list of percentages, fit all, fit selection; Ctrl with
//! the wheel zooms at the pointer, the wheel or the middle button pans), toggles
//! snapping and outlines of every item, previews the root at another size without
//! changing the file, and picks the working area's color.
//!
//! Hit testing uses the evaluated geometry from the last render, not GPUI hitboxes, and
//! respects clipping and z-order.
//!
//! Dropping a component from the library adds it inside the topmost container under the
//! pointer (or the root), with its top-left corner at the drop point.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    actions, canvas, deferred, div, point, prelude::*, px, App, Bounds, Context, CursorStyle, Div,
    Entity, FocusHandle, Hsla, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Point,
    Render, ScrollEvent, SharedString, Window,
};
use scene::{Evaluator, ItemId, Op, PropValue, Rect, Vec2};

use super::assets::AssetDrag;
use super::components::DraggedComponent;
use super::{panel_header, small_button, track_drag};
use crate::actions::{self, secondary};
use crate::commands;
use crate::controls_paint;
use crate::document::Document;
use crate::graph::{capture_bounds, polyline};
use crate::render::{GpuiMeasure, ItemBox, SceneRenderer};
use crate::selection::Selection;
use crate::snap::{self, Handle, ResizeMode, Targets};
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

actions!(
    canvas,
    [
        /// Zoom the canvas in one step.
        ZoomIn,
        /// Zoom the canvas out one step.
        ZoomOut,
        /// Zoom so the whole design fits.
        ZoomFitAll,
        /// Zoom so the selected items fit.
        ZoomFitSelection,
        /// Show the design at 100%.
        ZoomActual,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(secondary!("="), ZoomIn, Some("Canvas")),
        KeyBinding::new(secondary!("+"), ZoomIn, Some("Canvas")),
        KeyBinding::new(secondary!("-"), ZoomOut, Some("Canvas")),
        KeyBinding::new(secondary!("0"), ZoomFitAll, Some("Canvas")),
        KeyBinding::new(secondary!("1"), ZoomActual, Some("Canvas")),
        KeyBinding::new(secondary!("2"), ZoomFitSelection, Some("Canvas")),
    ]);
}

/// Pixels the pointer must travel before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 3.;
/// The zoom levels the list offers and the buttons step through.
pub const ZOOM_LEVELS: [f64; 13] = [0.1, 0.25, 0.5, 0.75, 1., 1.25, 1.5, 2., 3., 4., 6., 8., 16.];
const MIN_ZOOM: f64 = 0.05;
const MAX_ZOOM: f64 = 16.;
const MARKER: f32 = 7.;
/// The ring outside each corner that rotates instead of resizing.
const ROTATE_ZONE: f32 = 14.;

/// Working-area colors to pick from; the first is the theme's.
fn canvas_colors() -> [Hsla; 4] {
    [
        theme::canvas_bg(),
        gpui::rgb(0xf0f0f0).into(),
        gpui::rgb(0x808080).into(),
        gpui::rgb(0x000000).into(),
    ]
}

fn guide_color() -> Hsla {
    gpui::rgb(0xff3dc0).into()
}

enum Gesture {
    Move {
        start: Point<Pixels>,
        /// Each moved item with its `x` and `y` when the drag began.
        items: Vec<(ItemId, f64, f64)>,
        /// The moved items' bounds in scene units, for snapping.
        bounds: Rect,
        targets: Targets,
        /// The siblings the targets' sibling lines belong to, in order.
        siblings: Vec<ItemId>,
        /// What each axis snapped to on the last move, and the ops that moved them.
        hits: (Option<snap::Hit>, Option<snap::Hit>),
        last_ops: Vec<Op>,
        moved: bool,
    },
    Resize {
        start: Point<Pixels>,
        id: ItemId,
        handle: Handle,
        /// `x`, `y`, `width` and `height` in the parent when the drag began.
        local: Rect,
        /// The parent's top-left in scene units, to snap in scene coordinates.
        parent_origin: Vec2,
        targets: Targets,
        moved: bool,
    },
    Rotate {
        id: ItemId,
        /// The item's center in window pixels.
        center: Point<Pixels>,
        start_angle: f64,
        start_rotation: f64,
    },
    Pan {
        start: Point<Pixels>,
        start_pan: Point<f32>,
    },
    /// Dragging a point of a PathView's path.
    PathPoint {
        id: ItemId,
        index: usize,
        start: Point<Pixels>,
        path: scene::view_path::ViewPath,
    },
}

pub struct Canvas {
    document: Entity<Document>,
    selection: Entity<Selection>,
    /// Visible items in paint order, from the last render. Hit testing walks it backwards.
    boxes: Vec<ItemBox>,
    /// Items locked in the Navigator, which clicks pass through.
    locked: HashSet<ItemId>,
    /// Window position of the scene's top-left corner, captured during prepaint.
    origin: Rc<Cell<Point<Pixels>>>,
    /// The working area's bounds in the window, for fitting and zooming at the pointer.
    surface: Rc<Cell<Bounds<Pixels>>>,
    gesture: Option<Gesture>,
    zoom: f64,
    /// Offset of the design from the center of the working area, in pixels.
    pan: Point<f32>,
    snapping: bool,
    /// Snapping also anchors a moved item to what it snapped to.
    snap_anchors: bool,
    show_bounds: bool,
    /// The simulated data, whose timers the header can run.
    placeholders: Option<Entity<crate::placeholder::PlaceholderStore>>,
    /// Lines snapped to during the current drag: `(vertical, position in scene units)`.
    guides: Vec<(bool, f64)>,
    /// The size the root is previewed at, if set, without changing the file.
    override_size: Option<(f64, f64)>,
    size_fields: Option<(Entity<TextField>, Entity<TextField>)>,
    show_size: bool,
    zoom_menu: bool,
    /// The controls style menu is open.
    style_menu: bool,
    color: usize,
    /// Clicking the canvas focuses it, which commits any property field being edited and
    /// sends Escape to the workspace (to cancel a drag) rather than to that field.
    focus_handle: FocusHandle,
    /// The file last shown, to fit a newly shown file that does not fit the view.
    seen_file: u64,
    /// The design running in Play mode, which clicks go to instead of selecting.
    play: Option<crate::play::Play>,
    /// Moves Play mode's timers on while it runs.
    play_ticker: Option<gpui::Task<()>>,
    /// Where Play mode's console messages go.
    output: Option<crate::output::Sink>,
}

impl Canvas {
    #[cfg(test)]
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    /// Moves the selection with the arrow keys, unless a drag is under way.
    fn nudge(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        if self.gesture.is_none() {
            crate::clipboard::nudge(&self.document, dx, dy, cx);
        }
    }
}

fn number(document: &Document, id: ItemId, prop: &str) -> f64 {
    document
        .resolve(id, prop)
        .and_then(|v| v.as_f64())
        .unwrap_or(0.)
}

fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let l = a.origin.x.min(b.origin.x);
        let t = a.origin.y.min(b.origin.y);
        let r = (a.origin.x + a.size.x).max(b.origin.x + b.size.x);
        let bt = (a.origin.y + a.size.y).max(b.origin.y + b.size.y);
        Rect {
            origin: Vec2 { x: l, y: t },
            size: Vec2 {
                x: r - l,
                y: bt - t,
            },
        }
    })
}

impl Canvas {
    /// Shows a run button for the simulated data in the header.
    pub fn set_placeholders(
        &mut self,
        placeholders: Entity<crate::placeholder::PlaceholderStore>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(&placeholders, |_, _, cx| cx.notify()).detach();
        self.placeholders = Some(placeholders);
        cx.notify();
    }

    /// Runs or pauses the simulated data's timers.
    pub fn toggle_simulation(&mut self, cx: &mut Context<Self>) {
        if let Some(placeholders) = &self.placeholders {
            placeholders.update(cx, |store, cx| {
                let playing = store.is_playing();
                store.set_playing(!playing, cx);
            });
        }
    }

    pub fn new(
        document: Entity<Document>,
        selection: Entity<Selection>,
        cx: &mut Context<Self>,
    ) -> Self {
        // An edit while playing starts the design again, as it now is.
        cx.observe(&document, |this, document, cx| {
            let stale = this
                .play
                .as_ref()
                .is_some_and(|play| play.is_stale(document.read(cx).scene()));
            if stale {
                this.start_play(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            document,
            selection,
            boxes: Vec::new(),
            locked: HashSet::new(),
            origin: Rc::new(Cell::new(Point::default())),
            surface: Rc::new(Cell::new(Bounds::default())),
            gesture: None,
            zoom: 1.,
            pan: point(0., 0.),
            snapping: true,
            snap_anchors: false,
            show_bounds: false,
            placeholders: None,
            guides: Vec::new(),
            override_size: None,
            size_fields: None,
            show_size: false,
            zoom_menu: false,
            style_menu: false,
            color: 0,
            focus_handle: cx.focus_handle(),
            seen_file: 0,
            play: None,
            play_ticker: None,
            output: None,
        }
    }

    /// Sends Play mode's console messages to the Output view.
    pub fn set_output(&mut self, sink: crate::output::Sink) {
        self.output = Some(sink);
    }

    /// Whether the 2D view runs the design (Play) rather than editing it (Design).
    #[cfg(test)]
    pub fn is_playing(&self) -> bool {
        self.play.is_some()
    }

    /// Switches between Design and Play.
    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.play.take().is_some() {
            self.play_ticker = None;
            self.gesture = None;
        } else {
            self.start_play(cx);
        }
        cx.notify();
    }

    /// Starts the design afresh, from the document as it is now.
    fn start_play(&mut self, cx: &mut Context<Self>) {
        let document = self.document.read(cx);
        let dir = document
            .path()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf());
        let play = crate::play::Play::new(document.scene(), dir.as_deref());
        let timers = play.runtime.needs_clock();
        // Keys go to the design now, so nothing selected may be deleted or nudged.
        self.selection
            .update(cx, |selection, cx| selection.set(Vec::new(), cx));
        self.play = Some(play);
        self.gesture = None;
        self.flush_play_messages();
        self.play_ticker = timers.then(|| {
            cx.spawn(async move |this, cx| {
                const FRAME: web_time::Duration = web_time::Duration::from_millis(16);
                let mut last = web_time::Instant::now();
                loop {
                    cx.background_executor().timer(FRAME).await;
                    let now = web_time::Instant::now();
                    // At least a frame, so a slow clock (or a test's) still moves on, and
                    // at most a second, so a stall does not fire a burst.
                    let ms = (now.duration_since(last).as_secs_f64() * 1000.)
                        .clamp(FRAME.as_secs_f64() * 1000., 1000.);
                    last = now;
                    let alive = this.update(cx, |canvas, cx| {
                        if let Some(play) = &mut canvas.play {
                            play.runtime.advance(ms);
                            canvas.flush_play_messages();
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
        });
    }

    fn flush_play_messages(&mut self) {
        let Some(play) = &mut self.play else { return };
        let lines = play.messages();
        if let Some(sink) = self.output.as_ref().filter(|_| !lines.is_empty()) {
            sink.lock().unwrap().extend(lines);
        }
    }

    /// The pointer went down in Play mode: the topmost MouseArea or button under it takes
    /// the press.
    fn play_press(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let point = self.to_scene(position);
        let Some(play) = &self.play else { return };
        // An open ComboBox list takes the press: a row picks, anywhere else closes it.
        if let Some((combo, entries, _)) = play.open_combo() {
            let row = self.box_of(combo).and_then(|b| {
                let r = b.rect;
                crate::play::combo_rows((r.origin.x, r.origin.y, r.size.x, r.size.y), entries.len())
                    .iter()
                    .position(|&(x, y, w, h)| {
                        point.0 >= x && point.0 < x + w && point.1 >= y && point.1 < y + h
                    })
            });
            if let Some(play) = &mut self.play {
                play.pick_combo(row);
            }
            self.flush_play_messages();
            cx.notify();
            return;
        }
        let document = self.document.read(cx);
        let Some((id, target)) = play.target(document.scene(), &self.boxes, point) else {
            return;
        };
        let (origin, size) = self.box_of(id).map_or(((0., 0.), (0., 0.)), |b| {
            (
                (b.rect.origin.x, b.rect.origin.y),
                (b.rect.size.x, b.rect.size.y),
            )
        });
        let local = (point.0 - origin.0, point.1 - origin.1);
        if let Some(play) = &mut self.play {
            play.press(id, target, local, size, point);
        }
        self.flush_play_messages();
        cx.notify();
    }

    /// A point in the scene in `id`'s own coordinates, from its last drawn box.
    fn local_in(&self, id: ItemId, point: (f64, f64)) -> (f64, f64) {
        let origin = self
            .box_of(id)
            .map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
        (point.0 - origin.0, point.1 - origin.1)
    }

    /// The pointer moved in Play mode: hover, a pressed MouseArea's moves and its drag.
    fn play_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let point = self.to_scene(position);
        let Some(mut play) = self.play.take() else {
            return;
        };
        let document = self.document.read(cx);
        play.pointer_moved(document.scene(), &self.boxes, point, |id| {
            self.local_in(id, point)
        });
        self.play = Some(play);
        self.flush_play_messages();
        cx.notify();
    }

    /// The wheel in Play mode: a MouseArea's wheel handler, or a Flickable, list or grid
    /// scrolls. Whether the design took it.
    fn play_wheel(
        &mut self,
        position: Point<Pixels>,
        delta: (f64, f64),
        cx: &mut Context<Self>,
    ) -> bool {
        let point = self.to_scene(position);
        let Some(mut play) = self.play.take() else {
            return false;
        };
        let document = self.document.read(cx);
        let zoom = self.zoom;
        let took = play.wheel(
            document.scene(),
            &self.boxes,
            point,
            (delta.0 / zoom, delta.1 / zoom),
            |id| self.local_in(id, point),
            crate::render::view_extent,
        );
        self.play = Some(play);
        self.flush_play_messages();
        cx.notify();
        took
    }

    /// A key in Play mode goes to the design's focused item.
    fn play_key(&mut self, keystroke: &gpui::Keystroke, pressed: bool, cx: &mut Context<Self>) {
        let Some(play) = &mut self.play else { return };
        let key = qt_key(&keystroke.key);
        let text = keystroke.key_char.clone().unwrap_or_default();
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;
        let document = self.document.read(cx);
        play.key(document.scene(), &key, &text, command, pressed);
        self.flush_play_messages();
        cx.notify();
    }

    /// The pointer came up in Play mode: the pressed item is clicked if the pointer is
    /// still over it.
    fn play_release(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let point = self.to_scene(position);
        let Some(id) = self.play.as_ref().and_then(|play| play.pressed_item()) else {
            return;
        };
        let pressed = self.box_of(id).copied();
        let inside = pressed.is_some_and(|b| b.contains(point));
        let origin = pressed.map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
        let local = (point.0 - origin.0, point.1 - origin.1);
        let document = self.document.read(cx);
        if let Some(play) = &mut self.play {
            play.release(document.scene(), inside, local);
        }
        self.flush_play_messages();
        cx.notify();
    }

    /// A window position in scene units.
    fn to_scene(&self, position: Point<Pixels>) -> (f64, f64) {
        let origin = self.origin.get();
        (
            f64::from(f32::from(position.x - origin.x)) / self.zoom,
            f64::from(f32::from(position.y - origin.y)) / self.zoom,
        )
    }

    fn box_of(&self, id: ItemId) -> Option<&ItemBox> {
        self.boxes.iter().find(|b| b.id == id)
    }

    // Zoom and pan.

    /// Sets the zoom, keeping the scene point under `anchor` (a window position) in place,
    /// or the view's center when there is none.
    pub fn set_zoom(&mut self, zoom: f64, anchor: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let surface = self.surface.get();
        let anchor = anchor.unwrap_or(surface.center());
        // The design is centered in the surface, then offset by the pan, so a scene point p
        // is at center - root * zoom / 2 + pan + p * zoom.
        let (px_, py_) = self.to_scene(anchor);
        let root = self.root_size(cx);
        let center = surface.center();
        let pan_x = f32::from(anchor.x - center.x) as f64 - px_ * zoom + root.x * zoom / 2.;
        let pan_y = f32::from(anchor.y - center.y) as f64 - py_ * zoom + root.y * zoom / 2.;
        if surface.size.width > px(0.) {
            self.pan = point(pan_x as f32, pan_y as f32);
        }
        self.zoom = zoom;
        self.zoom_menu = false;
        cx.notify();
    }

    pub(crate) fn step_zoom(&mut self, up: bool, cx: &mut Context<Self>) {
        let next = if up {
            ZOOM_LEVELS.iter().copied().find(|z| *z > self.zoom + 1e-6)
        } else {
            ZOOM_LEVELS
                .iter()
                .rev()
                .copied()
                .find(|z| *z < self.zoom - 1e-6)
        };
        if let Some(zoom) = next {
            self.set_zoom(zoom, None, cx);
        }
    }

    fn root_size(&self, cx: &App) -> Vec2 {
        let doc = self.document.read(cx);
        self.box_of(doc.scene().root())
            .map(|b| b.rect.size)
            .unwrap_or_default()
    }

    /// Zooms so `rect` (scene units) fills most of the view, centered.
    fn fit(&mut self, rect: Rect, cx: &mut Context<Self>) {
        let surface = self.surface.get();
        let (w, h) = (
            f64::from(f32::from(surface.size.width)),
            f64::from(f32::from(surface.size.height)),
        );
        if w <= 0. || h <= 0. || rect.size.x <= 0. || rect.size.y <= 0. {
            return;
        }
        let zoom = ((w / rect.size.x).min(h / rect.size.y) * 0.9).clamp(MIN_ZOOM, MAX_ZOOM);
        let root = self.root_size(cx);
        let cx_ = rect.origin.x + rect.size.x / 2.;
        let cy_ = rect.origin.y + rect.size.y / 2.;
        self.pan = point(
            ((root.x / 2. - cx_) * zoom) as f32,
            ((root.y / 2. - cy_) * zoom) as f32,
        );
        self.zoom = zoom;
        self.zoom_menu = false;
        cx.notify();
    }

    pub(crate) fn fit_all(&mut self, cx: &mut Context<Self>) {
        let root = self.root_size(cx);
        self.fit(
            Rect {
                origin: Vec2::default(),
                size: root,
            },
            cx,
        );
    }

    pub(crate) fn fit_selection(&mut self, cx: &mut Context<Self>) {
        let selected = self.selection.read(cx).items().to_vec();
        let rects = selected
            .iter()
            .filter_map(|id| self.box_of(*id).map(|b| b.rect));
        match union(rects) {
            Some(rect) => self.fit(rect, cx),
            None => self.fit_all(cx),
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.));
        let zooming = event.modifiers.secondary(cx) || event.modifiers.control;
        if self.play.is_some() && !zooming {
            let delta = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
            if self.play_wheel(event.position, delta, cx) {
                cx.stop_propagation();
                return;
            }
        }
        if event.modifiers.secondary(cx) || event.modifiers.control {
            let factor = (f64::from(f32::from(delta.y)) * 0.005).exp();
            self.set_zoom(self.zoom * factor, Some(event.position), cx);
        } else {
            self.pan.x += f32::from(delta.x);
            self.pan.y += f32::from(delta.y);
            cx.notify();
        }
        cx.stop_propagation();
    }

    // Selecting and dragging.

    fn hit_test(&self, position: Point<Pixels>) -> Option<ItemId> {
        let local = self.to_scene(position);
        self.boxes
            .iter()
            .rev()
            .find(|b| b.contains(local) && !self.locked.contains(&b.id))
            .map(|b| b.id)
    }

    /// Where a component dropped at `position` goes: the topmost item under the pointer
    /// that is a container, or the root, and the drop point in that item's coordinates.
    fn drop_target(&self, position: Point<Pixels>, cx: &gpui::App) -> (ItemId, Point<f64>) {
        let local = self.to_scene(position);
        let scene = self.document.read(cx).scene();
        let mut target = self.hit_test(position).unwrap_or(scene.root());
        while target != scene.root() && !scene.type_info(target).is_some_and(|info| info.container)
        {
            target = scene
                .item(target)
                .and_then(|item| item.parent)
                .unwrap_or(scene.root());
        }
        // The root's box is the screen, at the scene origin, even if it was not drawn.
        let corner = self
            .boxes
            .iter()
            .find(|b| b.id == target)
            .map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
        (target, Point::new(local.0 - corner.0, local.1 - corner.1))
    }

    fn drop_component(
        &mut self,
        dragged: &DraggedComponent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let (parent, at) = self.drop_target(window.mouse_position(), cx);
        let index = self
            .document
            .read(cx)
            .scene()
            .item(parent)
            .map_or(0, |item| item.children.len());
        commands::insert_component(&self.document, dragged.type_name, parent, index, at, cx);
    }

    /// Lines to snap to for items inside `parent`, leaving out those being edited.
    fn targets(&self, parent: Option<ItemId>, moving: &[ItemId], cx: &App) -> Targets {
        self.targets_with_siblings(parent, moving, cx).0
    }

    /// The snap lines for items inside `parent`, and the siblings their lines belong to.
    fn targets_with_siblings(
        &self,
        parent: Option<ItemId>,
        moving: &[ItemId],
        cx: &App,
    ) -> (Targets, Vec<ItemId>) {
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let Some(parent) = parent else {
            return Default::default();
        };
        let Some(parent_box) = self.box_of(parent) else {
            return Default::default();
        };
        let siblings: Vec<(ItemId, Rect)> = scene
            .item(parent)
            .map(|item| item.children.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|id| !moving.contains(id))
            .filter_map(|id| self.box_of(id).map(|b| (id, b.rect)))
            .collect();
        let rects: Vec<Rect> = siblings.iter().map(|(_, r)| *r).collect();
        (
            Targets::new(parent_box.rect, &rects),
            siblings.into_iter().map(|(id, _)| id).collect(),
        )
    }

    /// Anchors the moved item to what it snapped to, as Qt Design Studio's "snapping with
    /// anchors" does. Anchors live in the base state, so other states move only.
    fn anchor_ops_for(
        &self,
        id: ItemId,
        hits: (Option<snap::Hit>, Option<snap::Hit>),
        siblings: &[ItemId],
        cx: &App,
    ) -> Vec<Op> {
        use crate::layout_commands::{self as layout, Anchor, Side};
        let doc = self.document.read(cx);
        if doc.active_state().is_some() {
            return Vec::new();
        }
        let scene = doc.scene();
        if layout::anchoring_blocked(scene, id).is_some() {
            return Vec::new();
        }
        let mut ops = Vec::new();
        for (horizontal, hit) in [(true, hits.0), (false, hits.1)] {
            let Some(hit) = hit else { continue };
            let side_of = |n: u8| match (horizontal, n) {
                (true, 0) => Side::Left,
                (true, 1) => Side::HorizontalCenter,
                (true, _) => Side::Right,
                (false, 0) => Side::Top,
                (false, 1) => Side::VerticalCenter,
                (false, _) => Side::Bottom,
            };
            let target = match hit.source.sibling {
                None => "parent".to_string(),
                Some(i) => match siblings.get(i).and_then(|s| scene.item(*s)) {
                    Some(item) => item.name.clone(),
                    None => continue,
                },
            };
            let anchor = Anchor::new(target, side_of(hit.source.line));
            ops.extend(layout::anchor_ops(
                scene,
                id,
                side_of(hit.edge),
                Some(anchor),
            ));
            // The anchor places the item on this axis now, so its position goes.
            ops.push(Op::SetProp {
                id,
                state: None,
                prop: if horizontal { "x" } else { "y" }.into(),
                value: None,
            });
        }
        ops
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.zoom_menu = false;
        if event.button == MouseButton::Middle {
            self.gesture = Some(Gesture::Pan {
                start: event.position,
                start_pan: self.pan,
            });
            cx.notify();
            return;
        }
        if self.play.is_some() {
            self.play_press(event.position, cx);
            return;
        }
        let hit = self.hit_test(event.position);
        let toggle = event.modifiers.shift || event.modifiers.secondary(cx);
        self.selection.update(cx, |selection, cx| match hit {
            Some(id) if toggle => selection.toggle(id, cx),
            Some(id) if !selection.contains(id) => selection.select(id, cx),
            Some(_) => {}
            None => selection.set(Vec::new(), cx),
        });
        let Some(hit) = hit else { return };
        if !self.selection.read(cx).contains(hit) {
            return;
        }

        // Move every selected item except the root and items whose ancestor also moves.
        let document = self.document.read(cx);
        let scene = document.scene();
        let selected = self.selection.read(cx).items().to_vec();
        let items: Vec<_> = selected
            .iter()
            .copied()
            .filter(|id| *id != scene.root())
            .filter(|id| {
                !selected
                    .iter()
                    .any(|other| other != id && scene.is_ancestor_or_self(*other, *id))
            })
            .map(|id| {
                // Start from where the item is drawn, which may come from a binding.
                match self.box_of(id) {
                    Some(b) => (id, b.local.x, b.local.y),
                    None => (id, number(document, id, "x"), number(document, id, "y")),
                }
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let label = match items.as_slice() {
            [(id, ..)] => format!(
                "Move {}",
                scene.item(*id).map_or("item", |item| item.name.as_str())
            ),
            _ => format!("Move {} items", items.len()),
        };
        let moving: Vec<ItemId> = items.iter().map(|(id, ..)| *id).collect();
        let parent = scene.item(moving[0]).and_then(|item| item.parent);
        let bounds = union(
            moving
                .iter()
                .filter_map(|id| self.box_of(*id).map(|b| b.rect)),
        )
        .unwrap_or_default();
        let (targets, siblings) = self.targets_with_siblings(parent, &moving, cx);
        self.document
            .update(cx, |doc, cx| doc.begin_gesture(label, cx));
        self.gesture = Some(Gesture::Move {
            start: event.position,
            items,
            bounds,
            targets,
            siblings,
            hits: (None, None),
            last_ops: Vec::new(),
            moved: false,
        });
        cx.notify();
    }

    fn begin_resize(
        &mut self,
        id: ItemId,
        handle: Handle,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(b) = self.box_of(id).copied() else {
            return;
        };
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let parent = scene.item(id).and_then(|item| item.parent);
        let parent_origin = parent
            .and_then(|p| self.box_of(p))
            .map(|p| p.rect.origin)
            .unwrap_or_default();
        let name = scene.item(id).map_or("item".into(), |i| i.name.clone());
        let targets = self.targets(parent, &[id], cx);
        self.document.update(cx, |doc, cx| {
            doc.begin_gesture(format!("Resize {name}"), cx)
        });
        self.gesture = Some(Gesture::Resize {
            start: position,
            id,
            handle,
            local: Rect {
                origin: b.local,
                size: b.rect.size,
            },
            parent_origin,
            targets,
            moved: false,
        });
        cx.notify();
    }

    fn begin_path_point(
        &mut self,
        id: ItemId,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(path) = self.document.read(cx).scene().view_path(id).cloned() else {
            return;
        };
        self.document
            .update(cx, |doc, cx| doc.begin_gesture("Edit path", cx));
        self.gesture = Some(Gesture::PathPoint {
            id,
            index,
            start: position,
            path,
        });
        cx.notify();
    }

    fn begin_rotate(&mut self, id: ItemId, position: Point<Pixels>, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(b) = self.box_of(id).copied() else {
            return;
        };
        let origin = self.origin.get();
        let center = point(
            origin.x + px(((b.rect.origin.x + b.rect.size.x / 2.) * self.zoom) as f32),
            origin.y + px(((b.rect.origin.y + b.rect.size.y / 2.) * self.zoom) as f32),
        );
        let doc = self.document.read(cx);
        let start_rotation = number(doc, id, "rotation");
        let name = doc
            .scene()
            .item(id)
            .map_or("item".into(), |i| i.name.clone());
        self.document.update(cx, |doc, cx| {
            doc.begin_gesture(format!("Rotate {name}"), cx)
        });
        self.gesture = Some(Gesture::Rotate {
            id,
            center,
            start_angle: angle(center, position),
            start_rotation,
        });
        cx.notify();
    }

    fn on_drag_move(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Gesture::Pan { start, start_pan }) = &self.gesture {
            self.pan = point(
                start_pan.x + f32::from(position.x - start.x),
                start_pan.y + f32::from(position.y - start.y),
            );
            cx.notify();
            return;
        }
        if !self.document.read(cx).gesture_active() {
            // Cancelled with Escape, or ended by another edit.
            self.gesture = None;
            self.guides.clear();
            cx.notify();
            return;
        }
        let modifiers = window.modifiers();
        let zoom = self.zoom;
        let threshold = if self.snapping && !modifiers.secondary(cx) {
            snap::THRESHOLD_PX / zoom
        } else {
            -1.
        };
        let state = self.document.read(cx).active_state();
        let set = |id, prop: &str, value: f64, round: bool| Op::SetProp {
            id,
            state,
            prop: prop.into(),
            value: Some(PropValue::Number(if round { value.round() } else { value })),
        };
        let mut guides = Vec::new();
        let ops: Vec<Op> = match self.gesture.as_mut() {
            Some(Gesture::Move {
                start,
                items,
                bounds,
                targets,
                hits,
                last_ops,
                moved,
                ..
            }) => {
                let dx = f32::from(position.x - start.x);
                let dy = f32::from(position.y - start.y);
                if !*moved && dx.abs().max(dy.abs()) < DRAG_THRESHOLD {
                    return;
                }
                *moved = true;
                let (dx, dy, hx, hy) = snap::snap_move_hits(
                    *bounds,
                    (f64::from(dx) / zoom).round(),
                    (f64::from(dy) / zoom).round(),
                    targets,
                    threshold,
                );
                guides.extend(hx.map(|h| (true, h.line)));
                guides.extend(hy.map(|h| (false, h.line)));
                *hits = (hx, hy);
                let ops: Vec<Op> = items
                    .iter()
                    .flat_map(|&(id, x, y)| {
                        [set(id, "x", x + dx, true), set(id, "y", y + dy, true)]
                    })
                    .collect();
                *last_ops = ops.clone();
                ops
            }
            Some(Gesture::Resize {
                start,
                id,
                handle,
                local,
                parent_origin,
                targets,
                moved,
            }) => {
                let dx = f32::from(position.x - start.x);
                let dy = f32::from(position.y - start.y);
                if !*moved && dx.abs().max(dy.abs()) < DRAG_THRESHOLD {
                    return;
                }
                *moved = true;
                let mode = ResizeMode {
                    from_center: modifiers.alt,
                    keep_aspect: modifiers.shift,
                };
                let origin = *parent_origin;
                let rect = snap::resize(
                    *local,
                    *handle,
                    (f64::from(dx) / zoom).round(),
                    (f64::from(dy) / zoom).round(),
                    mode,
                    |horizontal, v| {
                        let (lines, base) = if horizontal {
                            (&targets.xs, origin.x)
                        } else {
                            (&targets.ys, origin.y)
                        };
                        match snap::nearest(&[base + v], lines, threshold) {
                            Some((offset, line)) => {
                                guides.push((horizontal, line));
                                v + offset
                            }
                            None => v,
                        }
                    },
                );
                let id = *id;
                let mut ops = vec![
                    set(id, "width", rect.size.x, true),
                    set(id, "height", rect.size.y, true),
                ];
                if rect.origin.x != local.origin.x {
                    ops.push(set(id, "x", rect.origin.x, true));
                }
                if rect.origin.y != local.origin.y {
                    ops.push(set(id, "y", rect.origin.y, true));
                }
                ops
            }
            Some(Gesture::Rotate {
                id,
                center,
                start_angle,
                start_rotation,
            }) => {
                let r = snap::rotation(
                    *start_rotation,
                    *start_angle,
                    angle(*center, position),
                    modifiers.shift,
                    modifiers.alt,
                );
                vec![set(*id, "rotation", r, false)]
            }
            Some(Gesture::PathPoint {
                id,
                index,
                start,
                path,
            }) => {
                let dx = f64::from(f32::from(position.x - start.x)) / zoom;
                let dy = f64::from(f32::from(position.y - start.y)) / zoom;
                let (from, _) = path.handles()[*index];
                let to = ((from.0 + dx).round(), (from.1 + dy).round());
                vec![Op::SetViewPath {
                    id: *id,
                    path: Some(path.with_handle(*index, to)),
                }]
            }
            _ => return,
        };
        self.guides = guides;
        let _ = self.document.update(cx, |doc, cx| doc.preview(ops, cx));
        cx.notify();
    }

    fn on_drag_end(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.guides.clear();
        match self.gesture.take() {
            Some(Gesture::Pan { .. }) => cx.notify(),
            Some(Gesture::Move {
                items,
                siblings,
                hits,
                last_ops,
                moved: true,
                ..
            }) if self.snapping && self.snap_anchors && items.len() == 1 => {
                let anchors = self.anchor_ops_for(items[0].0, hits, &siblings, cx);
                self.document.update(cx, |doc, cx| {
                    if !anchors.is_empty() {
                        let mut ops = last_ops;
                        ops.extend(anchors);
                        let _ = doc.preview(ops, cx);
                    }
                    doc.commit_gesture(cx);
                });
                cx.notify();
            }
            Some(_) => {
                self.document.update(cx, |doc, cx| doc.commit_gesture(cx));
                cx.notify();
            }
            None => {}
        }
    }

    /// Adds the item for an asset dropped at the pointer: inside the topmost Item or
    /// Rectangle under it (else the root), placed where it was dropped.
    fn on_asset_drop(&mut self, drag: &AssetDrag, window: &mut Window, cx: &mut Context<Self>) {
        let local = self.to_scene(window.mouse_position());
        let doc = self.document.read(cx);
        let scene = doc.scene();
        let target = self
            .boxes
            .iter()
            .rev()
            .filter(|b| b.contains(local))
            .find(|b| {
                scene
                    .item(b.id)
                    .is_some_and(|item| matches!(item.type_name.as_str(), "Item" | "Rectangle"))
            });
        let (parent, x, y) = match target {
            Some(b) => (b.id, local.0 - b.rect.origin.x, local.1 - b.rect.origin.y),
            None => (scene.root(), local.0, local.1),
        };
        window.focus(&self.focus_handle, cx);
        commands::add_asset_item(&self.document, &drag.0, Some(parent), Some((x, y)), cx);
    }

    // The header's tools.

    fn ensure_size_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.size_fields.is_some() {
            return;
        }
        let root = self.root_size(cx);
        let mut make = |value: f64, cx: &mut Context<Self>| {
            let field = cx.new(|cx| TextField::new(format!("{value}"), window, cx));
            cx.subscribe(&field, |this, _, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(_) = event;
                this.apply_size_fields(cx);
            })
            .detach();
            field
        };
        let w = make(root.x, cx);
        let h = make(root.y, cx);
        self.size_fields = Some((w, h));
    }

    fn apply_size_fields(&mut self, cx: &mut Context<Self>) {
        let Some((w, h)) = &self.size_fields else {
            return;
        };
        let parse = |field: &Entity<TextField>| {
            field
                .read(cx)
                .text()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| *v > 0.)
        };
        if let (Some(w), Some(h)) = (parse(w), parse(h)) {
            self.override_size = Some((w, h));
        }
        cx.notify();
    }

    fn toggle_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_size = !self.show_size;
        if self.show_size {
            self.size_fields = None;
            self.ensure_size_fields(window, cx);
        } else {
            self.override_size = None;
        }
        cx.notify();
    }

    fn toolbar(&mut self, title: String, cx: &mut Context<Self>) -> Div {
        let zoom_menu = self
            .zoom_menu
            .then(|| deferred(self.zoom_menu(cx)).with_priority(1));
        let style_menu = self
            .style_menu
            .then(|| deferred(self.style_menu(cx)).with_priority(1));
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            small_button(id, label, true)
                .debug_selector(move || id.into())
                .when(on, |b| b.bg(theme::selection()))
        };
        let swatches = canvas_colors()
            .into_iter()
            .enumerate()
            .map(|(index, color)| {
                div()
                    .id(("canvas-color", index))
                    .size(px(12.))
                    .rounded_sm()
                    .border_1()
                    .border_color(if index == self.color {
                        theme::accent()
                    } else {
                        theme::border()
                    })
                    .bg(color)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = index;
                        cx.notify();
                    }))
            });
        let size_fields = self
            .show_size
            .then(|| self.size_fields.clone())
            .flatten()
            .map(|(w, h)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(44.)).child(w))
                    .child("×")
                    .child(div().w(px(44.)).child(h))
            });
        // After Go into Component: the file it was entered from, to go back to.
        let back = self.document.read(cx).back_target().map(|from| {
            let name = from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            div()
                .id("canvas-component-back")
                .debug_selector(|| "canvas-component-back".into())
                .flex_none()
                .px_1()
                .rounded_sm()
                .text_color(theme::accent())
                .cursor_pointer()
                .hover(|b| b.bg(theme::header_bg()))
                .child(format!("‹ {name}"))
                .on_click(cx.listener(|this, _, _, cx| {
                    crate::component_commands::go_back(&this.document, cx).detach();
                }))
        });
        panel_header("")
            .gap_2()
            .children(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(title),
            )
            .child(
                // Runs the design here, with no Qt: clicks go to its MouseAreas and
                // buttons instead of selecting.
                toggle(
                    "canvas-play",
                    if self.play.is_some() {
                        "■ Design"
                    } else {
                        "▶ Play"
                    },
                    self.play.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
            )
            .child(
                toggle("canvas-snap", "Snap", self.snapping).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.snapping = !this.snapping;
                        cx.notify();
                    },
                )),
            )
            .child(
                // Snapping with anchors: a moved item is anchored to what it snaps to.
                toggle("canvas-snap-anchors", "Anchors", self.snap_anchors).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.snap_anchors = !this.snap_anchors;
                        if this.snap_anchors {
                            this.snapping = true;
                        }
                        cx.notify();
                    },
                )),
            )
            .children(
                self.placeholders
                    .as_ref()
                    .filter(|p| p.read(cx).has_timers())
                    .map(|placeholders| {
                        let playing = placeholders.read(cx).is_playing();
                        toggle(
                            "canvas-simulate",
                            if playing { "❚❚ Data" } else { "▶ Data" },
                            playing,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_simulation(cx)))
                    }),
            )
            .child(
                toggle("canvas-bounds", "Bounds", self.show_bounds).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.show_bounds = !this.show_bounds;
                        cx.notify();
                    },
                )),
            )
            .child(
                toggle("canvas-size", "Size", self.show_size)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_size(window, cx))),
            )
            .children(size_fields)
            .child(
                div()
                    .relative()
                    .child(
                        small_button(
                            "canvas-style",
                            format!("{} ▾", controls_paint::current().name()),
                            true,
                        )
                        .debug_selector(|| "canvas-style".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.style_menu = !this.style_menu;
                            cx.notify();
                        })),
                    )
                    .children(style_menu),
            )
            .child(div().flex().gap_1().children(swatches))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        small_button("zoom-out", "−", true)
                            .on_click(cx.listener(|this, _, _, cx| this.step_zoom(false, cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                small_button(
                                    "zoom-level",
                                    format!("{}% ▾", (self.zoom * 100.).round()),
                                    true,
                                )
                                .min_w(px(56.))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.zoom_menu = !this.zoom_menu;
                                        cx.notify();
                                    },
                                )),
                            )
                            .children(zoom_menu),
                    )
                    .child(
                        small_button("zoom-in", "+", true)
                            .on_click(cx.listener(|this, _, _, cx| this.step_zoom(true, cx))),
                    )
                    .child(
                        small_button("zoom-fit", "Fit", true)
                            .on_click(cx.listener(|this, _, _, cx| this.fit_all(cx))),
                    )
                    .child(
                        small_button("zoom-fit-selection", "Fit selection", true)
                            .on_click(cx.listener(|this, _, _, cx| this.fit_selection(cx))),
                    ),
            )
    }

    /// The Qt Quick Controls styles, to draw controls in and save as the project's style.
    fn style_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = controls_paint::current();
        div()
            .occlude()
            .absolute()
            .top(px(22.))
            .left_0()
            .flex()
            .flex_col()
            .py_1()
            .bg(theme::header_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_lg()
            .text_xs()
            .whitespace_nowrap()
            .children(controls_paint::Style::ALL.into_iter().map(|style| {
                div()
                    .id(SharedString::from(format!("style-{}", style.name())))
                    .debug_selector(move || format!("style-{}", style.name()))
                    .px_3()
                    .py(px(2.))
                    .cursor_pointer()
                    .text_color(theme::text())
                    .when(style == current, |el| el.bg(theme::selection()))
                    .hover(|el| el.bg(theme::selection()))
                    .child(style.name())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_style(style, cx)))
            }))
    }

    /// Draws controls in `style` and saves it as the project's style in
    /// `qtquickcontrols2.conf`, where Qt reads it.
    pub fn set_style(&mut self, style: controls_paint::Style, cx: &mut Context<Self>) {
        self.style_menu = false;
        controls_paint::set_current(style);
        let path = self.document.read(cx).path().map(|p| p.to_path_buf());
        if let Some((file, dir)) = path.as_deref().and_then(|p| Some((p, p.parent()?))) {
            let conf = controls_paint::find_conf(dir).unwrap_or_else(|| {
                crate::handoff::find_project(file)
                    .and_then(|project| project.parent().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| dir.to_path_buf())
                    .join(controls_paint::CONF_FILE)
            });
            let old = std::fs::read_to_string(&conf).unwrap_or_default();
            let new = controls_paint::write_style(&old, style);
            if new != old {
                if let Err(err) = std::fs::write(&conf, new) {
                    let message = format!("Could not save the style to {}: {err}", conf.display());
                    self.document
                        .update(cx, |doc, cx| doc.report_error(message, cx));
                }
            }
        }
        cx.notify();
    }

    fn zoom_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top(px(22.))
            .left_0()
            .flex()
            .flex_col()
            .py_1()
            .bg(theme::header_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_lg()
            .text_xs()
            .whitespace_nowrap()
            .children(ZOOM_LEVELS.iter().map(|&zoom| {
                let on = (zoom - self.zoom).abs() < 1e-6;
                div()
                    .id(SharedString::from(format!("zoom-{zoom}")))
                    .px_3()
                    .py(px(2.))
                    .cursor_pointer()
                    .text_color(theme::text())
                    .when(on, |el| el.bg(theme::selection()))
                    .hover(|el| el.bg(theme::selection()))
                    .child(format!("{}%", zoom * 100.))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_zoom(zoom, None, cx)))
            }))
    }

    /// Markers on the selected item's edges and corners, and the rotation zones outside its
    /// corners, positioned in the design's pixels.
    fn markers(&self, id: ItemId, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(b) = self.box_of(id) else {
            return Vec::new();
        };
        let z = self.zoom;
        let (l, t) = (b.rect.origin.x * z, b.rect.origin.y * z);
        let (w, h) = (b.rect.size.x * z, b.rect.size.y * z);
        let mut out = Vec::new();
        let corners = b.corners();
        let turned = b.quad.is_some();
        for handle in Handle::ALL.into_iter().filter(|h| h.is_corner()) {
            let corner = match (handle.x, handle.y) {
                (-1, -1) => corners[0],
                (1, -1) => corners[1],
                (1, 1) => corners[2],
                _ => corners[3],
            };
            let (x, y) = (corner.0 * z, corner.1 * z);
            // The zone sits diagonally outside the corner.
            let zx = x as f32 + if handle.x < 0 { -ROTATE_ZONE } else { 0. };
            let zy = y as f32 + if handle.y < 0 { -ROTATE_ZONE } else { 0. };
            out.push(
                div()
                    .id(SharedString::from(format!(
                        "rotate-{}-{}",
                        handle.x, handle.y
                    )))
                    .absolute()
                    .left(px(zx))
                    .top(px(zy))
                    .size(px(ROTATE_ZONE))
                    .cursor(CursorStyle::Crosshair)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.begin_rotate(id, event.position, cx);
                        }),
                    )
                    .into_any_element(),
            );
        }
        out.extend(self.path_handles(id, cx));
        // A turned item is resized in Properties; its frame keeps only the turn zones.
        for handle in Handle::ALL.into_iter().filter(|_| !turned) {
            let x = l + w * f64::from(handle.x + 1) / 2.;
            let y = t + h * f64::from(handle.y + 1) / 2.;
            let cursor = match (handle.x, handle.y) {
                (0, _) => CursorStyle::ResizeUpDown,
                (_, 0) => CursorStyle::ResizeLeftRight,
                (a, b) if a == b => CursorStyle::ResizeUpLeftDownRight,
                _ => CursorStyle::ResizeUpRightDownLeft,
            };
            out.push(
                div()
                    .id(SharedString::from(format!(
                        "marker-{}-{}",
                        handle.x, handle.y
                    )))
                    .absolute()
                    .left(px(x as f32 - MARKER / 2.))
                    .top(px(y as f32 - MARKER / 2.))
                    .size(px(MARKER))
                    .bg(gpui::white())
                    .border_1()
                    .border_color(theme::accent())
                    .cursor(cursor)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.begin_resize(id, handle, event.position, cx);
                        }),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

impl Canvas {
    /// A PathView's path drawn over it, with a handle on each point (round) and control
    /// point (square) to drag.
    fn path_handles(&self, id: ItemId, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let Some(b) = self.box_of(id).filter(|b| b.quad.is_none()) else {
            return Vec::new();
        };
        let Some(path) = self.document.read(cx).scene().view_path(id).cloned() else {
            return Vec::new();
        };
        let z = self.zoom;
        let (l, t) = (b.rect.origin.x, b.rect.origin.y);
        let to_screen = move |(x, y): (f64, f64)| ((l + x) * z, (t + y) * z);
        let line: Vec<(f64, f64)> = path.polyline(24).into_iter().map(to_screen).collect();
        // Control points are tied to the points they shape by thin lines.
        let mut ties = Vec::new();
        let mut from = (path.start_x, path.start_y);
        for segment in &path.segments {
            match *segment {
                scene::view_path::PathSegment::Quad {
                    x,
                    y,
                    control_x,
                    control_y,
                } => {
                    ties.push((to_screen(from), to_screen((control_x, control_y))));
                    ties.push((to_screen((x, y)), to_screen((control_x, control_y))));
                }
                scene::view_path::PathSegment::Cubic {
                    x,
                    y,
                    control1_x,
                    control1_y,
                    control2_x,
                    control2_y,
                } => {
                    ties.push((to_screen(from), to_screen((control1_x, control1_y))));
                    ties.push((to_screen((x, y)), to_screen((control2_x, control2_y))));
                }
                scene::view_path::PathSegment::Line { .. } => {}
            }
            from = segment.end();
        }
        let mut out = vec![canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, _, window, _| {
                let at = |(x, y): (f64, f64)| {
                    point(
                        bounds.origin.x + px(x as f32),
                        bounds.origin.y + px(y as f32),
                    )
                };
                let mut builder = gpui::PathBuilder::stroke(px(1.5));
                if let Some(first) = line.first() {
                    builder.move_to(at(*first));
                    for p in &line[1..] {
                        builder.line_to(at(*p));
                    }
                }
                if let Ok(built) = builder.build() {
                    window.paint_path(built, theme::accent());
                }
                let mut builder = gpui::PathBuilder::stroke(px(1.));
                for (a, b) in &ties {
                    builder.move_to(at(*a));
                    builder.line_to(at(*b));
                }
                if let Ok(built) = builder.build() {
                    window.paint_path(built, theme::accent().opacity(0.6));
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element()];
        for (index, (p, kind)) in path.handles().into_iter().enumerate() {
            let (x, y) = to_screen(p);
            let control = kind == scene::view_path::HandleKind::Control;
            out.push(
                div()
                    .id(("path-handle", index))
                    .debug_selector(move || format!("path-handle-{index}"))
                    .absolute()
                    .left(px(x as f32 - MARKER / 2. - 1.))
                    .top(px(y as f32 - MARKER / 2. - 1.))
                    .size(px(MARKER + 2.))
                    .bg(if control {
                        theme::accent()
                    } else {
                        gpui::white()
                    })
                    .border_1()
                    .border_color(theme::accent())
                    .when(!control, |d| d.rounded_full())
                    .cursor(CursorStyle::Crosshair)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.begin_path_point(id, index, event.position, cx);
                        }),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

/// The angle in degrees from `center` to `p`, clockwise from the x axis as in Qt.
fn angle(center: Point<Pixels>, p: Point<Pixels>) -> f64 {
    let dx = f64::from(f32::from(p.x - center.x));
    let dy = f64::from(f32::from(p.y - center.y));
    dy.atan2(dx).to_degrees()
}

impl Render for Canvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.show_size {
            self.ensure_size_fields(window, cx);
        }
        // A newly shown file starts at 100%, or zoomed to fit when it is larger.
        let (serial, root) = {
            let doc = self.document.read(cx);
            let eval = Evaluator::new(doc.scene(), None).with_default_root_size();
            (doc.file_serial(), eval.geometry(doc.scene().root()).size)
        };
        let surface = self.surface.get().size;
        let (w, h) = (
            f64::from(f32::from(surface.width)),
            f64::from(f32::from(surface.height)),
        );
        if serial != self.seen_file && w > 0. {
            self.seen_file = serial;
            // Controls draw in the style the file's project sets.
            let dir = self
                .document
                .read(cx)
                .path()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()));
            let style = dir
                .as_deref()
                .and_then(controls_paint::find_conf)
                .and_then(|conf| std::fs::read_to_string(conf).ok())
                .and_then(|text| controls_paint::read_style(&text))
                .unwrap_or(controls_paint::Style::Basic);
            controls_paint::set_current(style);
            // Another file starts at 100%, or zoomed out to fit.
            self.zoom = if (root.x > w || root.y > h) && root.x > 0. && root.y > 0. {
                ((w / root.x).min(h / root.y) * 0.9).clamp(MIN_ZOOM, MAX_ZOOM)
            } else {
                1.
            };
            self.pan = point(0., 0.);
        }
        let zoom = self.zoom;
        let document = self.document.read(cx);
        let measure = GpuiMeasure {
            text_system: window.text_system(),
            default_font: window.text_style().font(),
            base_dir: document
                .path()
                .and_then(|p| p.parent())
                .map(|p| p.to_path_buf()),
        };
        let root_id = document.scene().root();
        // An enabled timeline's values at the playhead win, as in Document::resolve.
        // A running design shows its own state and timeline frame.
        let (state, timeline) = match &self.play {
            Some(play) => (
                play.runtime.state(),
                play.runtime
                    .timeline()
                    .map_or((None, 0.), |(t, frame)| (Some(t), frame)),
            ),
            None => (
                document.active_state(),
                (document.timeline(), document.frame()),
            ),
        };
        let mut eval = Evaluator::with_measure(document.scene(), state, &measure)
            .with_timeline(timeline.0, timeline.1);
        if let Some(play) = &self.play {
            eval = play.apply(eval);
        }
        if let Some((w, h)) = self.override_size {
            eval = eval
                .with_override(root_id, "width", PropValue::Number(w))
                .with_override(root_id, "height", PropValue::Number(h));
        }
        let eval = eval.with_default_root_size();
        let (hidden, bare) = document.canvas_filter();
        let locked: HashSet<ItemId> = document
            .scene()
            .items()
            .map(|item| item.id)
            .filter(|id| document.is_locked(*id))
            .collect();
        let mut renderer = SceneRenderer {
            eval: &eval,
            base_dir: document
                .path()
                .and_then(|path| path.parent())
                .map(|dir| dir.to_path_buf()),
            boxes: Vec::new(),
            scale: zoom,
            hidden,
            bare,
            force_visible: None,
        };
        let scene = renderer.render_root();
        self.boxes = renderer.boxes;
        self.locked = locked;
        let selection = self.selection.read(cx);
        // Play mode shows the design as it runs, without the editor's marks.
        let selected: Vec<ItemId> = if self.play.is_some() {
            Vec::new()
        } else {
            selection.items().to_vec()
        };

        let root_size = eval.geometry(root_id).size;
        let (width, height) = ((root_size.x * zoom) as f32, (root_size.y * zoom) as f32);
        let outline = |b: &ItemBox, color: Hsla, thick: bool| -> gpui::AnyElement {
            if b.quad.is_some() {
                let mut points: Vec<Point<Pixels>> = b
                    .corners()
                    .iter()
                    .map(|(x, y)| point(px((x * zoom) as f32), px((y * zoom) as f32)))
                    .collect();
                points.push(points[0]);
                return polyline(points, color, if thick { 2. } else { 1. }).into_any_element();
            }
            let r = b.rect;
            let inset = if thick { 1. } else { 0. };
            div()
                .absolute()
                .left(px((r.origin.x * zoom) as f32 - inset))
                .top(px((r.origin.y * zoom) as f32 - inset))
                .w(px((r.size.x * zoom) as f32 + 2. * inset))
                .h(px((r.size.y * zoom) as f32 + 2. * inset))
                .when(thick, |el| el.border_2())
                .when(!thick, |el| el.border_1())
                .border_color(color)
                .into_any_element()
        };
        let bounds_outlines: Vec<gpui::AnyElement> = if self.show_bounds {
            let color = theme::accent().opacity(0.5);
            self.boxes
                .iter()
                .map(|b| outline(b, color, false))
                .collect()
        } else {
            Vec::new()
        };
        // Marks such as translation test results.
        let marks = document.marks();
        let mark_outlines: Vec<gpui::AnyElement> = self
            .boxes
            .iter()
            .filter_map(|b| {
                let color = marks.get(&b.id)?;
                Some(outline(b, crate::color_picker::hsla(*color), true))
            })
            .collect();
        let outlines: Vec<gpui::AnyElement> = self
            .boxes
            .iter()
            .filter(|b| selected.contains(&b.id))
            .map(|b| outline(b, theme::accent(), true))
            .collect();
        let guides: Vec<gpui::AnyElement> = self
            .guides
            .iter()
            .map(|&(vertical, at)| {
                let at = (at * zoom) as f32;
                let el = div().absolute().bg(guide_color());
                if vertical {
                    el.left(px(at)).top(px(-4000.)).w(px(1.)).h(px(8000.))
                } else {
                    el.top(px(at)).left(px(-4000.)).h(px(1.)).w(px(8000.))
                }
                .into_any_element()
            })
            .collect();
        let play_marks = match &mut self.play {
            Some(play) => play_overlay(play, &eval, &measure, &self.boxes, zoom),
            None => Vec::new(),
        };

        let markers = match (selected.as_slice(), &self.gesture) {
            ([id], None | Some(Gesture::Resize { .. })) => self.markers(*id, cx),
            ([id], Some(Gesture::PathPoint { .. })) => self.path_handles(*id, cx),
            _ => Vec::new(),
        };

        let origin = self.origin.clone();
        let screen = div()
            .debug_selector(|| "canvas-screen".into())
            .relative()
            .left(px(self.pan.x))
            .top(px(self.pan.y))
            .flex_none()
            .w(px(width))
            .h(px(height))
            .shadow_lg()
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(scene)
            .children(bounds_outlines)
            .children(mark_outlines)
            .children(outlines)
            .children(guides)
            .children(markers)
            .children(play_marks);

        let document = self.document.read(cx);
        let root_name = document
            .scene()
            .item(root_id)
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let state_name = document
            .active_state()
            .and_then(|id| document.scene().state(id))
            .map_or("base state".to_string(), |state| {
                format!("state: {}", state.name)
            });
        let preview = match self.override_size {
            Some((w, h)) => format!("  ·  previewing {w} × {h}"),
            None => String::new(),
        };
        let title = format!("2D  ·  {root_name}  ·  {state_name}{preview}");
        let gesture_active = self.gesture.is_some();
        let toolbar = self.toolbar(title, cx);

        div()
            .key_context("Canvas")
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.step_zoom(true, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.step_zoom(false, cx)))
            .on_action(cx.listener(|this, _: &ZoomFitAll, _, cx| this.fit_all(cx)))
            .on_action(cx.listener(|this, _: &ZoomFitSelection, _, cx| this.fit_selection(cx)))
            .on_action(cx.listener(|this, _: &ZoomActual, _, cx| this.set_zoom(1., None, cx)))
            .on_action(cx.listener(|this, _: &actions::NudgeLeft, _, cx| this.nudge(-1., 0., cx)))
            .on_action(cx.listener(|this, _: &actions::NudgeRight, _, cx| this.nudge(1., 0., cx)))
            .on_action(cx.listener(|this, _: &actions::NudgeUp, _, cx| this.nudge(0., -1., cx)))
            .on_action(cx.listener(|this, _: &actions::NudgeDown, _, cx| this.nudge(0., 1., cx)))
            .on_action(
                cx.listener(|this, _: &actions::NudgeLeftFar, _, cx| this.nudge(-10., 0., cx)),
            )
            .on_action(
                cx.listener(|this, _: &actions::NudgeRightFar, _, cx| this.nudge(10., 0., cx)),
            )
            .on_action(cx.listener(|this, _: &actions::NudgeUpFar, _, cx| this.nudge(0., -10., cx)))
            .on_action(
                cx.listener(|this, _: &actions::NudgeDownFar, _, cx| this.nudge(0., 10., cx)),
            )
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(toolbar)
            .child(
                div()
                    .id("canvas-surface")
                    .track_focus(&self.focus_handle)
                    .relative()
                    .flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .overflow_hidden()
                    .bg(canvas_colors()[self.color])
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .drag_over::<DraggedComponent>(|surface, _, _, _| {
                        surface.border_2().border_color(theme::accent())
                    })
                    .on_drop(cx.listener(Self::drop_component))
                    .debug_selector(|| "canvas-surface".into())
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseUpEvent, window, cx| {
                            if this.play.is_some() {
                                this.play_release(event.position, cx);
                            }
                            this.on_drag_end(window, cx)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, _, window, cx| this.on_drag_end(window, cx)),
                    )
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                        if this.play.is_some() {
                            this.play_move(event.position, cx);
                        }
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if this.play.is_some() {
                            this.play_key(&event.keystroke, true, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, cx| {
                        if this.play.is_some() {
                            this.play_key(&event.keystroke, false, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_drop(cx.listener(Self::on_asset_drop))
                    .child(capture_bounds(self.surface.clone()))
                    .child(screen)
                    .when(gesture_active, |el| {
                        el.child(track_drag(
                            cx.entity(),
                            Self::on_drag_move,
                            Self::on_drag_end,
                        ))
                    }),
            )
    }
}

/// What Play mode draws over the design: the focused text field's cursor and an open
/// ComboBox's list.
fn play_overlay(
    play: &mut crate::play::Play,
    eval: &Evaluator,
    measure: &dyn scene::eval::TextMeasure,
    boxes: &[ItemBox],
    zoom: f64,
) -> Vec<gpui::AnyElement> {
    let p = controls_paint::palette(controls_paint::current());
    let at = |x: f64, y: f64, w: f64, h: f64| {
        div()
            .absolute()
            .left(px((x * zoom) as f32))
            .top(px((y * zoom) as f32))
            .w(px((w * zoom) as f32))
            .h(px((h * zoom) as f32))
    };
    let mut out = Vec::new();
    if let Some((id, cursor)) = play.text_cursor(eval.document()) {
        if let Some(b) = boxes.iter().find(|b| b.id == id) {
            let text = play.runtime.value(id, "text").to_text();
            let before: String = text.chars().take(cursor).collect();
            let line = before.rsplit('\n').next().unwrap_or("");
            let type_name = eval
                .document()
                .item(id)
                .map(|item| item.type_name.clone())
                .unwrap_or_default();
            // Controls draw their text at 14 px, 10 px in, centred in the first line.
            let control = matches!(type_name.as_str(), "TextField" | "TextArea");
            let (font, left, top, height) = if control {
                let font = scene::eval::Font {
                    family: None,
                    pixel_size: 14.,
                    bold: false,
                    italic: false,
                };
                let first = if type_name == "TextField" {
                    b.rect.size.y
                } else {
                    b.rect.size.y.min(24.)
                };
                (font, 10., (first - 18.) / 2., 18.)
            } else {
                let font = eval.font(id);
                let height = font.line_height();
                (font, 0., 0., height)
            };
            let width = measure.measure(line, &font, None).x;
            out.push(
                at(
                    b.rect.origin.x + left + width,
                    b.rect.origin.y + top,
                    0.,
                    height,
                )
                .w(px(1.5))
                .bg(crate::render::hsla(p.text))
                .into_any_element(),
            );
        }
    }
    if let Some((id, entries, current)) = play.open_combo() {
        if let Some(b) = boxes.iter().find(|b| b.id == id) {
            let r = b.rect;
            let rows = crate::play::combo_rows(
                (r.origin.x, r.origin.y, r.size.x, r.size.y),
                entries.len(),
            );
            if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                out.push(
                    at(first.0, first.1, first.2, last.1 + last.3 - first.1)
                        .bg(crate::render::hsla(p.pane))
                        .border_1()
                        .border_color(crate::render::hsla(p.frame))
                        .shadow_md()
                        .into_any_element(),
                );
            }
            for (i, ((x, y, w, h), entry)) in rows.into_iter().zip(entries).enumerate() {
                let picked = i as i64 == current;
                out.push(
                    at(x, y, w, h)
                        .flex()
                        .items_center()
                        .pl(px((12. * zoom) as f32))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px((14. * zoom) as f32))
                        .when(picked, |d| {
                            d.bg(crate::render::hsla(scene::Rgba { a: 0.2, ..p.accent }))
                        })
                        .text_color(crate::render::hsla(p.text))
                        .child(entry)
                        .into_any_element(),
                );
            }
        }
    }
    out
}

/// Qt's name for a key, as `Keys` handlers compare `event.key` with `Qt.Key_Return`.
fn qt_key(key: &str) -> String {
    let named = match key {
        "enter" => "Return",
        "escape" => "Escape",
        "space" => "Space",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "shift" => "Shift",
        "control" => "Control",
        "alt" => "Alt",
        "platform" | "cmd" | "super" => "Meta",
        "-" => "Minus",
        "=" => "Equal",
        "+" => "Plus",
        "*" => "Asterisk",
        "#" => "NumberSign",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        ";" => "Semicolon",
        "'" => "Apostrophe",
        _ => "",
    };
    if !named.is_empty() {
        return format!("Key_{named}");
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => format!("Key_{}", c.to_ascii_uppercase()),
        // Function keys: f1 to f35.
        (Some('f'), Some(_)) if key[1..].chars().all(|c| c.is_ascii_digit()) => {
            format!("Key_F{}", &key[1..])
        }
        _ => format!("Key_{key}"),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext};

    use crate::controls_paint::{self, Style};
    use crate::workspace::Workspace;

    #[gpui::test]
    fn play_mode_runs_click_handlers_without_qt(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        let text = "import QtQuick\n\nRectangle {\n    id: root\n    width: 400\n    height: 300\n    color: \"white\"\n    property int count: 0\n    function bump() { count += 1; console.log(\"count\", count) }\n\n    Rectangle {\n        id: button\n        width: 100\n        height: 100\n        color: area.pressed ? \"red\" : \"blue\"\n\n        MouseArea {\n            id: area\n            anchors.fill: parent\n            onClicked: root.bump()\n        }\n    }\n\n    Text {\n        id: label\n        y: 200\n        text: \"Count \" + root.count\n    }\n}\n";
        std::fs::write(&file, text).unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let canvas = workspace.read_with(cx, |w, _| w.canvas().clone());
        let (root, label) = document.read_with(cx, |doc, _| {
            (
                doc.scene().root(),
                doc.scene().find_by_name("label").unwrap().id,
            )
        });
        canvas.update(cx, |canvas, cx| canvas.toggle_play(cx));
        cx.run_until_parked();
        assert!(canvas.read_with(cx, |canvas, _| canvas.is_playing()));
        let screen = cx.debug_bounds("canvas-screen").unwrap();
        let k = f32::from(screen.size.width) / 400.;
        let inside = gpui::point(
            screen.origin.x + gpui::px(50. * k),
            screen.origin.y + gpui::px(50. * k),
        );
        for _ in 0..2 {
            cx.simulate_mouse_down(inside, gpui::MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(inside, gpui::MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        }
        canvas.read_with(cx, |canvas, _| {
            let play = canvas.play.as_ref().unwrap();
            assert_eq!(play.runtime.value(root, "count"), scene::Value::Number(2.));
            assert_eq!(
                play.runtime.value(label, "text"),
                scene::Value::String("Count 2".into())
            );
        });
        // A click on the canvas in Play mode does not select, and the file is unchanged.
        document.read_with(cx, |doc, cx| {
            assert!(doc.selection().read(cx).items().is_empty());
            assert_eq!(doc.scene().to_qml(), text);
        });
        // Back in Design mode, the design shows as the file has it.
        canvas.update(cx, |canvas, cx| canvas.toggle_play(cx));
        assert!(!canvas.read_with(cx, |canvas, _| canvas.is_playing()));
    }

    #[gpui::test]
    fn play_mode_hovers_drags_scrolls_and_takes_keys(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        let text = r#"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300
    property string log: ""

    Rectangle {
        id: knob
        width: 50
        height: 50
        color: hover.containsMouse ? "red" : "blue"

        MouseArea {
            id: hover
            anchors.fill: parent
            hoverEnabled: true
            drag.target: knob
            drag.maximumX: 100
            drag.axis: Drag.XAxis
            onEntered: root.log = root.log + "in "
            onExited: root.log = root.log + "out "
            onClicked: root.log = root.log + "click "
        }
    }

    Flickable {
        id: flick
        x: 200
        width: 200
        height: 100
        contentHeight: 400

        Rectangle {
            width: 200
            height: 400
        }
    }

    Item {
        id: keys
        focus: true
        Keys.onLeftPressed: root.log = root.log + "left "
    }
}
"#;
        std::fs::write(&file, text).unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let canvas = workspace.read_with(cx, |w, _| w.canvas().clone());
        let (root, knob, flick) = document.read_with(cx, |doc, _| {
            let find = |name: &str| doc.scene().find_by_name(name).unwrap().id;
            (doc.scene().root(), find("knob"), find("flick"))
        });
        canvas.update(cx, |canvas, cx| canvas.toggle_play(cx));
        cx.run_until_parked();
        let screen = cx.debug_bounds("canvas-screen").unwrap();
        let k = f32::from(screen.size.width) / 400.;
        let at = |x: f32, y: f32| {
            gpui::point(
                screen.origin.x + gpui::px(x * k),
                screen.origin.y + gpui::px(y * k),
            )
        };
        let value = |cx: &mut gpui::VisualTestContext, id, prop: &str| {
            canvas.read_with(cx, |canvas, _| {
                canvas.play.as_ref().unwrap().runtime.value(id, prop)
            })
        };
        // Hover in and out.
        cx.simulate_mouse_move(at(25., 25.), None, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            value(cx, knob, "color").to_color(),
            Some(scene::Rgba::rgb(0xff0000))
        );
        cx.simulate_mouse_move(at(150., 150.), None, Modifiers::none());
        // Drag the knob along x, past its maximum: it is not a click.
        cx.simulate_mouse_move(at(25., 25.), None, Modifiers::none());
        cx.simulate_mouse_down(at(25., 25.), gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(at(85., 45.), gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(value(cx, knob, "x"), scene::Value::Number(60.));
        assert_eq!(value(cx, knob, "y"), scene::Value::Number(0.));
        cx.simulate_mouse_move(at(225., 25.), gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at(225., 25.), gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(value(cx, knob, "x"), scene::Value::Number(100.));
        // The wheel scrolls the Flickable within its content.
        for _ in 0..3 {
            cx.simulate_event(gpui::ScrollEvent {
                position: at(300., 50.),
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-150. * k))),
                ..Default::default()
            });
        }
        cx.run_until_parked();
        assert_eq!(value(cx, flick, "contentY"), scene::Value::Number(300.));
        // Keys go to the focused item.
        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        assert_eq!(
            value(cx, root, "log"),
            scene::Value::String("in out in out left ".into())
        );
        document.read_with(cx, |doc, _| assert_eq!(doc.scene().to_qml(), text));
    }

    #[gpui::test]
    fn play_mode_works_controls(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        let text = r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 400

    ComboBox {
        id: combo
        width: 140
        height: 40
        model: ["Red", "Green", "Blue"]
    }

    Slider {
        id: slider
        y: 200
        width: 200
        height: 40
        from: 0
        to: 100
    }

    TextField {
        id: field
        y: 300
        width: 200
        height: 40
    }
}
"#;
        std::fs::write(&file, text).unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let canvas = workspace.read_with(cx, |w, _| w.canvas().clone());
        let (combo, slider, field) = document.read_with(cx, |doc, _| {
            let find = |name: &str| doc.scene().find_by_name(name).unwrap().id;
            (find("combo"), find("slider"), find("field"))
        });
        canvas.update(cx, |canvas, cx| canvas.toggle_play(cx));
        cx.run_until_parked();
        let screen = cx.debug_bounds("canvas-screen").unwrap();
        let k = f32::from(screen.size.width) / 400.;
        let at = |x: f32, y: f32| {
            gpui::point(
                screen.origin.x + gpui::px(x * k),
                screen.origin.y + gpui::px(y * k),
            )
        };
        let value = |cx: &mut gpui::VisualTestContext, id, prop: &str| {
            canvas.read_with(cx, |canvas, _| {
                canvas.play.as_ref().unwrap().runtime.value(id, prop)
            })
        };
        let click = |cx: &mut gpui::VisualTestContext, x: f32, y: f32| {
            cx.simulate_mouse_down(at(x, y), gpui::MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(at(x, y), gpui::MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        };
        // The list opens under the box; its third row picks Blue.
        click(cx, 20., 20.);
        click(cx, 20., 140.);
        assert_eq!(value(cx, combo, "currentIndex"), scene::Value::Number(2.));
        // A slider follows a drag to its end.
        cx.simulate_mouse_down(at(100., 220.), gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(at(300., 220.), gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at(300., 220.), gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(value(cx, slider, "value"), scene::Value::Number(100.));
        // A clicked field takes typing.
        click(cx, 50., 320.);
        cx.simulate_keystrokes("h i backspace o");
        cx.run_until_parked();
        assert_eq!(value(cx, field, "text"), scene::Value::String("ho".into()));
        document.read_with(cx, |doc, _| assert_eq!(doc.scene().to_qml(), text));
    }

    #[gpui::test]
    fn play_mode_animates_transitions_on_the_clock(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        let text = r#"import QtQuick

Rectangle {
    id: root
    width: 400
    height: 300

    Rectangle {
        id: box
        width: 100
        height: 100
        color: "blue"

        MouseArea {
            anchors.fill: parent
            onClicked: root.state = "moved"
        }
    }

    states: [
        State {
            name: "moved"
            PropertyChanges {
                target: box
                x: 200
            }
        }
    ]

    transitions: [
        Transition {
            NumberAnimation {
                properties: "x"
                duration: 200
            }
        }
    ]
}
"#;
        std::fs::write(&file, text).unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let canvas = workspace.read_with(cx, |w, _| w.canvas().clone());
        let b = document.read_with(cx, |doc, _| doc.scene().find_by_name("box").unwrap().id);
        canvas.update(cx, |canvas, cx| canvas.toggle_play(cx));
        cx.run_until_parked();
        let screen = cx.debug_bounds("canvas-screen").unwrap();
        let k = f32::from(screen.size.width) / 400.;
        let inside = gpui::point(
            screen.origin.x + gpui::px(50. * k),
            screen.origin.y + gpui::px(50. * k),
        );
        cx.simulate_mouse_down(inside, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(inside, gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        let x = |cx: &mut gpui::VisualTestContext| {
            canvas.read_with(cx, |canvas, _| {
                canvas
                    .play
                    .as_ref()
                    .unwrap()
                    .runtime
                    .value(b, "x")
                    .to_number()
            })
        };
        assert_eq!(x(cx), 0.);
        // The window's clock moves the transition on.
        for _ in 0..30 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(16));
            cx.run_until_parked();
        }
        assert_eq!(x(cx), 200.);
    }

    #[gpui::test]
    fn a_path_views_points_are_dragged_on_the_canvas(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        std::fs::write(
            &file,
            "import QtQuick\n\nItem {\n    width: 400\n    height: 300\n\n    PathView {\n        id: view\n        width: 250\n        height: 250\n        path: Path {\n            startX: 20\n            startY: 100\n            PathQuad { x: 220; y: 100; controlX: 120; controlY: 20 }\n        }\n    }\n}\n",
        )
        .unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        let view = document.read_with(cx, |doc, _| doc.scene().find_by_name("view").unwrap().id);
        document.update(cx, |doc, cx| {
            doc.selection().update(cx, |s, cx| s.select(view, cx));
        });
        cx.run_until_parked();
        let screen = cx.debug_bounds("canvas-screen").unwrap();
        let k = f32::from(screen.size.width) / 400.;
        // Three handles: the start, the end and the control point.
        assert!(cx.debug_bounds("path-handle-2").is_some());
        assert!(cx.debug_bounds("path-handle-3").is_none());
        let from = cx.debug_bounds("path-handle-2").unwrap().center();
        let to = gpui::point(from.x + gpui::px(30. * k), from.y + gpui::px(40. * k));
        cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        document.read_with(cx, |doc, _| {
            let path = doc.scene().view_path(view).unwrap();
            assert_eq!(
                path.segments[0],
                scene::view_path::PathSegment::Quad {
                    x: 220.,
                    y: 100.,
                    control_x: 150.,
                    control_y: 60.
                }
            );
            assert_eq!(doc.undo_label(), Some("Edit path"));
            assert!(doc.scene().to_qml().contains("controlX: 150; controlY: 60"));
        });
        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            assert_eq!(
                doc.scene().to_qml(),
                std::fs::read_to_string(&file).unwrap()
            );
        });
    }

    #[gpui::test]
    fn snapping_with_anchors_anchors_the_moved_item(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Screen.qml");
        std::fs::write(
            &file,
            "import QtQuick\n\nItem {\n    width: 400\n    height: 300\n    Rectangle { id: box; x: 100; y: 60; width: 50; height: 50 }\n    Rectangle { id: other; x: 300; y: 200; width: 50; height: 50 }\n}\n",
        )
        .unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let screen = cx
            .debug_bounds("canvas-screen")
            .expect("the design is shown");
        let k = f32::from(screen.size.width) / 400.;
        let at = |x: f32, y: f32| {
            gpui::point(
                screen.origin.x + gpui::px(x * k),
                screen.origin.y + gpui::px(y * k),
            )
        };
        let toggle = cx.debug_bounds("canvas-snap-anchors").unwrap().center();
        cx.simulate_click(toggle, Modifiers::none());
        cx.run_until_parked();
        // Drag the box's left edge to 12 units from the parent: it snaps to the padding.
        cx.simulate_mouse_down(at(125., 85.), gpui::MouseButton::Left, Modifiers::none());
        for step in 1..=4 {
            let x = 125. - 88. * step as f32 / 4.;
            cx.simulate_mouse_move(at(x, 85.), gpui::MouseButton::Left, Modifiers::none());
        }
        cx.simulate_mouse_up(at(37., 85.), gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        let document = workspace.read_with(cx, |w, _| w.document().clone());
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let id = scene.find_by_name("box").unwrap().id;
            let binding = |name: &str| scene.file_binding(id, name).map(|e| e.source.clone());
            assert_eq!(binding("anchors.left").as_deref(), Some("parent.left"));
            assert_eq!(binding("anchors.leftMargin").as_deref(), Some("10"));
            assert_eq!(
                binding("anchors.top"),
                None,
                "nothing to snap to vertically"
            );
            let item = scene.find_by_name("box").unwrap();
            assert!(!item.props.contains_key("x"), "the anchor places it");
            assert!(item.props.contains_key("y"));
        });
        // One undo removes the move and the anchors together.
        document.update(cx, |doc, cx| doc.undo(cx));
        document.read_with(cx, |doc, _| {
            let scene = doc.scene();
            let id = scene.find_by_name("box").unwrap().id;
            assert!(scene.file_binding(id, "anchors.left").is_none());
        });
    }

    #[gpui::test]
    fn the_style_picker_draws_and_saves_the_projects_style(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("App.qmlproject"), "Project {}\n").unwrap();
        let content = dir.path().join("content");
        std::fs::create_dir(&content).unwrap();
        let file = content.join("Screen.ui.qml");
        std::fs::write(
            &file,
            "import QtQuick\nimport QtQuick.Controls\n\nItem {\n    width: 200\n    height: 100\n    Button { text: \"Go\" }\n}\n",
        )
        .unwrap();
        cx.update(crate::text_field::bind_keys);
        let (_workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, Modifiers::none());
            cx.run_until_parked();
        };
        click("canvas-style", cx);
        click("style-Material", cx);
        assert_eq!(controls_paint::current(), Style::Material);
        // Saved beside the project file, where Qt reads it.
        let conf = std::fs::read_to_string(dir.path().join(controls_paint::CONF_FILE)).unwrap();
        assert_eq!(conf, "[Controls]\nStyle=Material\n");
        assert!(cx.debug_bounds("style-Basic").is_none(), "the menu closes");
        controls_paint::set_current(Style::Basic);
    }
}
