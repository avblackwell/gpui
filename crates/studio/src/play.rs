//! Play mode: the 2D view runs the design instead of editing it, with no Qt. Clicks go to
//! the design's MouseAreas and buttons, whose handlers run in [`runtime::Runtime`]; what
//! they change is laid over the document while it is drawn, and timers run on the
//! window's clock. Leaving Play mode, or editing the design, starts it afresh.

use std::path::Path;

use runtime::Runtime;
use scene::{Evaluator, ItemId, SceneDocument, Value};
use serde_json::json;

use crate::render::ItemBox;

/// How a pressed item takes the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    MouseArea,
    /// A Qt Quick Controls button, which toggles `checked` when it is checkable.
    Button {
        checkable: bool,
    },
}

/// The design running in the 2D view.
pub struct Play {
    pub runtime: Runtime,
    /// The file as it was when play started, to start again when it changes.
    qml: String,
    /// The item the pointer went down on, and how it takes the click.
    pressed: Option<(ItemId, Target)>,
    /// What the pointer is over: hover-enabled MouseAreas and buttons.
    hovered: Vec<(ItemId, Target)>,
    /// A MouseArea's `drag.target` being dragged.
    drag: Option<Drag>,
}

/// A press on a MouseArea with a `drag.target`, which moves that item.
struct Drag {
    target: ItemId,
    /// Where the press was, in scene units.
    from: (f64, f64),
    /// The target's `x` and `y` then.
    start: (f64, f64),
    /// Whether it moved past the threshold, which makes it a drag rather than a click.
    active: bool,
}

/// Pixels the pointer moves before a press on a MouseArea with a drag target drags.
const DRAG_THRESHOLD: f64 = 4.;

/// The buttons of Qt Quick Controls, and whether each is checkable unless it says.
fn button(type_name: &str) -> Option<bool> {
    let short = type_name.rsplit('.').next().unwrap_or(type_name);
    Some(match short {
        "Button" | "RoundButton" | "ToolButton" | "DelayButton" | "ItemDelegate"
        | "SwipeDelegate" | "MenuItem" | "AbstractButton" => false,
        "CheckBox" | "RadioButton" | "Switch" | "TabButton" | "CheckDelegate" | "RadioDelegate"
        | "SwitchDelegate" => true,
        _ => return None,
    })
}

impl Play {
    pub fn new(doc: &SceneDocument, dir: Option<&Path>) -> Self {
        Self {
            runtime: Runtime::new(doc, dir),
            qml: doc.to_qml(),
            pressed: None,
            hovered: Vec::new(),
            drag: None,
        }
    }

    /// Whether `doc` is no longer the design that is running.
    pub fn is_stale(&self, doc: &SceneDocument) -> bool {
        doc.to_qml() != self.qml
    }

    /// `eval` with what the design changed while running laid over it.
    pub fn apply<'a>(&self, mut eval: Evaluator<'a>) -> Evaluator<'a> {
        for (id, prop, value) in self.runtime.overrides() {
            eval = eval.with_override(id, &prop, value);
        }
        eval
    }

    /// The topmost item under `point` (in scene units) that takes clicks, and how.
    pub fn target(
        &self,
        doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
    ) -> Option<(ItemId, Target)> {
        boxes
            .iter()
            .rev()
            .filter(|b| b.contains(point))
            .find_map(|b| {
                let item = doc.item(b.id)?;
                let target = if item.type_name.rsplit('.').next() == Some("MouseArea") {
                    Target::MouseArea
                } else {
                    let checkable = button(&item.type_name)?;
                    let given = self.runtime.value(b.id, "checkable");
                    Target::Button {
                        checkable: checkable || given == Value::Bool(true),
                    }
                };
                (self.runtime.value(b.id, "enabled") != Value::Bool(false))
                    .then_some((b.id, target))
            })
    }

    fn mouse(local: (f64, f64)) -> serde_json::Value {
        json!({
            "x": local.0,
            "y": local.1,
            "button": "LeftButton",
            "buttons": "LeftButton",
            "modifiers": 0,
            "accepted": true,
            "wasHeld": false,
            "isClick": true,
        })
    }

    /// The pointer went down on `id` at `local`, in its own coordinates, `point` in the
    /// scene's.
    pub fn press(&mut self, id: ItemId, target: Target, local: (f64, f64), point: (f64, f64)) {
        self.pressed = Some((id, target));
        self.drag = None;
        if target == Target::MouseArea {
            if let Value::Item(dragged) = self.runtime.value(id, "drag.target") {
                let start = (
                    self.runtime.value(dragged, "x").to_number(),
                    self.runtime.value(dragged, "y").to_number(),
                );
                self.drag = Some(Drag {
                    target: dragged,
                    from: point,
                    start,
                    active: false,
                });
            }
        }
        match target {
            Target::MouseArea => {
                self.runtime.input(id, "mouseX", json!(local.0));
                self.runtime.input(id, "mouseY", json!(local.1));
                self.runtime.input(id, "pressed", json!(true));
                self.runtime.input(id, "containsPress", json!(true));
                self.runtime.emit(id, "pressed", &[Self::mouse(local)]);
            }
            Target::Button { .. } => {
                self.runtime.input(id, "pressed", json!(true));
                self.runtime.input(id, "down", json!(true));
                self.runtime.emit(id, "pressed", &[]);
            }
        }
    }

    /// The pointer came up, over the pressed item (`inside`) or not.
    pub fn release(&mut self, inside: bool, local: (f64, f64)) {
        let Some((id, target)) = self.pressed.take() else {
            return;
        };
        let dragged = self.drag.take().is_some_and(|drag| drag.active);
        if dragged {
            self.runtime.input(id, "drag.active", json!(false));
        }
        match target {
            Target::MouseArea => {
                self.runtime.input(id, "pressed", json!(false));
                self.runtime.input(id, "containsPress", json!(false));
                self.runtime.emit(id, "released", &[Self::mouse(local)]);
                // A press that dragged its target is not a click, as in Qt.
                if inside && !dragged {
                    self.runtime.emit(id, "clicked", &[Self::mouse(local)]);
                }
            }
            Target::Button { checkable } => {
                self.runtime.input(id, "pressed", json!(false));
                self.runtime.input(id, "down", json!(false));
                self.runtime.emit(id, "released", &[]);
                if inside {
                    if checkable {
                        let checked = self.runtime.value(id, "checked") == Value::Bool(true);
                        self.runtime.input(id, "checked", json!(!checked));
                        self.runtime.emit(id, "toggled", &[]);
                    }
                    self.runtime.emit(id, "clicked", &[]);
                }
            }
        }
    }

    /// Whether a MouseArea takes hover: only when its `hoverEnabled` is set. Buttons do
    /// on the desktop.
    fn hovers(&self, id: ItemId, target: Target) -> bool {
        match target {
            Target::MouseArea => {
                self.runtime.declared(id, "hoverEnabled")
                    && self.runtime.value(id, "hoverEnabled") == Value::Bool(true)
            }
            Target::Button { .. } => true,
        }
    }

    /// Every item under `point` that takes hover, topmost first.
    fn hover_targets(
        &self,
        doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
    ) -> Vec<(ItemId, Target)> {
        boxes
            .iter()
            .rev()
            .filter(|b| b.contains(point))
            .filter_map(|b| {
                let item = doc.item(b.id)?;
                let target = if item.type_name.rsplit('.').next() == Some("MouseArea") {
                    Target::MouseArea
                } else {
                    Target::Button {
                        checkable: button(&item.type_name)?,
                    }
                };
                (self.hovers(b.id, target)
                    && self.runtime.value(b.id, "enabled") != Value::Bool(false))
                .then_some((b.id, target))
            })
            .collect()
    }

    /// The pointer moved to `point` (scene units). `local_of` gives a point in an item's
    /// own coordinates. Hover follows it, and a pressed MouseArea gets the move and drags
    /// its `drag.target`.
    pub fn pointer_moved(
        &mut self,
        doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
        local_of: impl Fn(ItemId) -> (f64, f64),
    ) {
        let now = self.hover_targets(doc, boxes, point);
        let left: Vec<_> = self
            .hovered
            .iter()
            .filter(|h| !now.contains(h))
            .copied()
            .collect();
        let entered: Vec<_> = now
            .iter()
            .filter(|h| !self.hovered.contains(h))
            .copied()
            .collect();
        self.hovered = now.clone();
        for (id, target) in left {
            match target {
                Target::MouseArea => {
                    // A pressed area keeps containsMouse off until the pointer is back.
                    self.runtime.input(id, "containsMouse", json!(false));
                    self.runtime.emit(id, "exited", &[]);
                }
                Target::Button { .. } => self.runtime.input(id, "hovered", json!(false)),
            }
        }
        for (id, target) in entered {
            match target {
                Target::MouseArea => {
                    self.runtime.input(id, "containsMouse", json!(true));
                    self.runtime.emit(id, "entered", &[]);
                }
                Target::Button { .. } => self.runtime.input(id, "hovered", json!(true)),
            }
        }
        // Areas under the pointer that hover, and a pressed one, hear the move.
        let mut moved: Vec<ItemId> = now
            .iter()
            .filter(|(_, t)| *t == Target::MouseArea)
            .map(|(id, _)| *id)
            .collect();
        if let Some((id, Target::MouseArea)) = self.pressed {
            if !moved.contains(&id) {
                moved.push(id);
            }
        }
        for id in moved {
            let local = local_of(id);
            self.runtime.input(id, "mouseX", json!(local.0));
            self.runtime.input(id, "mouseY", json!(local.1));
            self.runtime
                .emit(id, "positionChanged", &[Self::mouse(local)]);
        }
        if let (Some((area, _)), Some(drag)) = (self.pressed, self.drag.as_mut()) {
            let (dx, dy) = (point.0 - drag.from.0, point.1 - drag.from.1);
            if !drag.active && dx.hypot(dy) >= DRAG_THRESHOLD {
                drag.active = true;
                self.runtime.input(area, "drag.active", json!(true));
            }
            let Some(drag) = self.drag.as_ref().filter(|d| d.active) else {
                return;
            };
            let axis = self.runtime.value(area, "drag.axis").to_text();
            let limit = |name: &str, fallback: f64| {
                self.runtime
                    .value(area, &format!("drag.{name}"))
                    .as_number()
                    .unwrap_or(fallback)
            };
            let (min_x, max_x) = (
                limit("minimumX", f64::NEG_INFINITY),
                limit("maximumX", f64::INFINITY),
            );
            let (min_y, max_y) = (
                limit("minimumY", f64::NEG_INFINITY),
                limit("maximumY", f64::INFINITY),
            );
            let (target, start) = (drag.target, drag.start);
            if !axis.ends_with("YAxis") || axis.contains("XAndY") {
                let x = (start.0 + dx).max(min_x).min(max_x);
                self.runtime.input(target, "x", json!(x));
            }
            if !axis.ends_with("XAxis") || axis.contains("XAndY") {
                let y = (start.1 + dy).max(min_y).min(max_y);
                self.runtime.input(target, "y", json!(y));
            }
        }
    }

    /// The wheel turned by `delta` pixels over `point`: the topmost MouseArea with a wheel
    /// handler gets it, else the topmost Flickable, list or grid scrolls, within its
    /// content. `extent` gives a list's or grid's content length.
    pub fn wheel(
        &mut self,
        doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
        delta: (f64, f64),
        local_of: impl Fn(ItemId) -> (f64, f64),
        extent: impl Fn(ItemId) -> Option<f64>,
    ) -> bool {
        for b in boxes.iter().rev().filter(|b| b.contains(point)) {
            let Some(item) = doc.item(b.id) else { continue };
            let short = item.type_name.rsplit('.').next().unwrap_or(&item.type_name);
            if short == "MouseArea" && self.runtime.handles(b.id, "wheel") {
                let local = local_of(b.id);
                let wheel = json!({
                    "x": local.0,
                    "y": local.1,
                    "angleDelta": { "x": delta.0 * 1.2, "y": delta.1 * 1.2 },
                    "pixelDelta": { "x": delta.0, "y": delta.1 },
                    "buttons": 0,
                    "modifiers": 0,
                    "inverted": false,
                    "accepted": true,
                });
                self.runtime.emit(b.id, "wheel", &[wheel]);
                return true;
            }
            if !matches!(short, "Flickable" | "ListView" | "GridView") {
                continue;
            }
            if self.runtime.value(b.id, "interactive") == Value::Bool(false) {
                continue;
            }
            let size = (b.rect.size.x, b.rect.size.y);
            let number = |prop: &str| self.runtime.value(b.id, prop).as_number().unwrap_or(0.);
            let horizontal = short == "ListView"
                && self.runtime.value(b.id, "orientation").to_text() == "Horizontal";
            let (max_x, max_y) = if short == "Flickable" {
                (
                    (number("contentWidth") - size.0).max(0.),
                    (number("contentHeight") - size.1).max(0.),
                )
            } else if horizontal {
                ((extent(b.id).unwrap_or(0.) - size.0).max(0.), 0.)
            } else {
                (0., (extent(b.id).unwrap_or(0.) - size.1).max(0.))
            };
            if max_x <= 0. && max_y <= 0. {
                continue;
            }
            // A vertical wheel scrolls a horizontal list.
            let (dx, dy) = if horizontal && delta.0 == 0. {
                (delta.1, 0.)
            } else {
                delta
            };
            let (x, y) = (number("contentX"), number("contentY"));
            let (nx, ny) = ((x - dx).clamp(0., max_x), (y - dy).clamp(0., max_y));
            if nx != x {
                self.runtime.input(b.id, "contentX", json!(nx));
            }
            if ny != y {
                self.runtime.input(b.id, "contentY", json!(ny));
            }
            return true;
        }
        false
    }

    /// A key went down (or up) with Qt's name for it and the text it types.
    pub fn key(&mut self, key: &str, text: &str, pressed: bool) {
        self.runtime.key(key, text, 0, pressed);
    }

    /// The item the pointer is down on, if any.
    pub fn pressed_item(&self) -> Option<ItemId> {
        self.pressed.map(|(id, _)| id)
    }

    /// What the design printed, for the Output view.
    pub fn messages(&mut self) -> Vec<crate::output::Line> {
        self.runtime
            .take_messages()
            .into_iter()
            .map(|text| crate::output::Line {
                source: crate::output::Source::Preview,
                error: text.starts_with("error:"),
                text: format!("Play: {text}"),
            })
            .collect()
    }
}
