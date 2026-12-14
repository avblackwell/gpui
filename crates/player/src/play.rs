//! Play mode: the 2D view runs the design instead of editing it, with no Qt. Clicks go to
//! the design's MouseAreas and buttons, whose handlers run in [`runtime::Runtime`]; what
//! they change is laid over the document while it is drawn, and timers run on the
//! window's clock. Leaving Play mode, or editing the design, starts it afresh.

use std::path::Path;

use runtime::Runtime;
use scene::{Evaluator, ItemId, SceneDocument, Value};
use serde_json::json;

use gpui::{div, prelude::*, px};
use scene::eval::TextMeasure;

use crate::render::ItemBox;

/// How a pressed item takes the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    MouseArea,
    /// A Qt Quick Controls button, which toggles `checked` when it is checkable. An
    /// exclusive one (a radio button, a tab) is checked by a click and unchecks its
    /// siblings.
    Button {
        checkable: bool,
        exclusive: bool,
    },
    /// A control whose value follows the pointer while it is down.
    Slider(Slide),
    /// A SpinBox, stepped by its − and + ends.
    SpinBox,
    /// A ComboBox, which opens a list to pick from.
    ComboBox,
    /// A Tumbler, turned by the wheel or by a click on a row.
    Tumbler,
    /// A text field or area, which takes focus and typing.
    Text {
        multiline: bool,
    },
}

/// The controls a drag sets the value of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Slider,
    Range,
    Dial,
}

/// The design running in the 2D view.
pub struct Play {
    pub runtime: Runtime,
    /// The design that runs: the file's, with its popups as items (see
    /// [`SceneDocument::with_popups`]). Draw this one.
    doc: std::rc::Rc<SceneDocument>,
    /// The file as it was when play started, to start again when it changes.
    qml: String,
    /// The item the pointer went down on, how it takes the click, and its size then.
    pressed: Option<(ItemId, Target)>,
    pressed_size: (f64, f64),
    /// Which end of a SpinBox (`-1` or `1`) or handle of a RangeSlider (`0` first, `1`
    /// second) the press is on.
    part: i8,
    /// What the pointer is over: hover-enabled MouseAreas and controls.
    hovered: Vec<(ItemId, Target)>,
    /// A MouseArea's `drag.target` being dragged.
    drag: Option<Drag>,
    /// The ComboBox whose list is open.
    open_combo: Option<ItemId>,
    /// Where the text cursor is in the focused text field, in characters.
    cursor: Option<(ItemId, usize)>,
    /// Wheel movement not yet turned into a Tumbler step.
    wheel_rest: f64,
    /// Where each character of each text field drawn last frame is, to put the cursor
    /// where a click or drag is. See [`overlay`].
    text_layouts: std::collections::HashMap<ItemId, TextLayout>,
}

/// Where the characters of a text field are, relative to its corner: per line, the
/// index of its first character, its top, its height and the `x` of each place the
/// cursor can be on it.
#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    pub lines: Vec<(usize, f64, f64, Vec<f64>)>,
}

impl TextLayout {
    /// The place in the text nearest `local`.
    pub fn index_at(&self, local: (f64, f64)) -> usize {
        let Some(line) = self
            .lines
            .iter()
            .rev()
            .find(|(_, top, _, _)| *top <= local.1)
            .or(self.lines.first())
        else {
            return 0;
        };
        let (start, _, _, xs) = line;
        let nearest = xs
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1 - local.0)
                    .abs()
                    .partial_cmp(&(b.1 - local.0).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map_or(0, |(i, _)| i);
        start + nearest
    }

    /// Where place `index` is: its `x`, the line's top and height.
    pub fn place(&self, index: usize) -> Option<(f64, f64, f64)> {
        let (start, top, height, xs) = self
            .lines
            .iter()
            .rev()
            .find(|(start, ..)| *start <= index)?;
        let x = xs.get(index - start).or(xs.last()).copied().unwrap_or(0.);
        Some((x, *top, *height))
    }
}

/// What a running design asks of the clipboard: to hold the text cut or copied, or for
/// the text to paste (with [`Play::paste`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardRequest {
    Write(String),
    Read,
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

/// Pixels of wheel movement that turn a Tumbler by one row.
const WHEEL_STEP: f64 = 40.;

fn short(type_name: &str) -> &str {
    type_name.rsplit('.').next().unwrap_or(type_name)
}

/// The buttons of Qt Quick Controls: whether each is checkable unless it says, and
/// whether it is exclusive among its siblings.
fn button(type_name: &str) -> Option<(bool, bool)> {
    Some(match short(type_name) {
        "Button" | "RoundButton" | "ToolButton" | "DelayButton" | "ItemDelegate"
        | "SwipeDelegate" | "MenuItem" | "AbstractButton" => (false, false),
        "CheckBox" | "Switch" | "CheckDelegate" | "SwitchDelegate" => (true, false),
        "RadioButton" | "TabButton" | "RadioDelegate" => (true, true),
        _ => return None,
    })
}

/// How an item of `type_name` takes the pointer, before its own properties say more.
fn kind(type_name: &str) -> Option<Target> {
    Some(match short(type_name) {
        "MouseArea" => Target::MouseArea,
        "Slider" => Target::Slider(Slide::Slider),
        "RangeSlider" => Target::Slider(Slide::Range),
        "Dial" => Target::Slider(Slide::Dial),
        "SpinBox" => Target::SpinBox,
        "ComboBox" => Target::ComboBox,
        "Tumbler" => Target::Tumbler,
        "TextField" | "TextInput" => Target::Text { multiline: false },
        "TextArea" | "TextEdit" => Target::Text { multiline: true },
        other => {
            let (checkable, exclusive) = button(other)?;
            Target::Button {
                checkable,
                exclusive,
            }
        }
    })
}

/// The entries a ComboBox or Tumbler shows: an array's items, or `0..n` for a number.
pub fn entries(model: &Value) -> Vec<String> {
    match model {
        Value::Array(items) => items.iter().map(Value::to_text).collect(),
        Value::Number(n) => (0..n.max(0.) as usize).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// The rows of an open ComboBox list under the box at `x, y` of size `w, h`, one row per
/// entry, as `(x, y, w, h)` in scene units.
pub fn combo_rows(rect: (f64, f64, f64, f64), count: usize) -> Vec<(f64, f64, f64, f64)> {
    let (x, y, w, h) = rect;
    (0..count)
        .map(|i| (x, y + h + i as f64 * h, w, h))
        .collect()
}

impl Play {
    pub fn new(doc: &SceneDocument, dir: Option<&Path>) -> Self {
        let running = std::rc::Rc::new(doc.with_popups());
        Self {
            runtime: Runtime::new(&running, dir),
            doc: running,
            qml: doc.to_qml(),
            pressed: None,
            pressed_size: (0., 0.),
            part: 0,
            hovered: Vec::new(),
            drag: None,
            open_combo: None,
            cursor: None,
            wheel_rest: 0.,
            text_layouts: Default::default(),
        }
    }

    /// The design that runs, to draw: the file's, with its popups as items.
    pub fn document(&self) -> std::rc::Rc<SceneDocument> {
        self.doc.clone()
    }

    /// The popups that are open, last opened (drawn on top) last.
    pub fn open_popups(&self) -> Vec<ItemId> {
        self.doc
            .items()
            .filter(|item| scene::controls::is_popup(&item.type_name))
            .map(|item| item.id)
            .filter(|id| self.runtime.value(*id, "visible") == Value::Bool(true))
            .collect()
    }

    /// The Menu that `id` is in, if any.
    fn menu_of(&self, id: ItemId) -> Option<ItemId> {
        let mut at = self.doc.item(id)?.parent;
        while let Some(parent) = at {
            let item = self.doc.item(parent)?;
            if short(&item.type_name) == "Menu" {
                return Some(parent);
            }
            at = item.parent;
        }
        None
    }

    /// Whether the design said a popup closes on `what` (`CloseOnPressOutside`,
    /// `CloseOnEscape`): by default it does.
    fn closes_on(&self, popup: ItemId, what: &str) -> bool {
        match self.runtime.value(popup, "closePolicy") {
            Value::Undefined | Value::Null => true,
            policy => {
                let text = policy.to_text();
                text.contains(what)
                    || (what == "CloseOnPressOutside" && text.contains("CloseOnPressOutsideParent"))
            }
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
        for (id, elements) in self.runtime.lists() {
            eval = eval.with_list(id, elements);
        }
        eval
    }

    /// The topmost item under `point` (in scene units) that takes clicks, and how.
    pub fn target(
        &self,
        _doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
    ) -> Option<(ItemId, Target)> {
        boxes
            .iter()
            .rev()
            .filter(|b| b.contains(point))
            .find_map(|b| {
                let target = match kind(&self.runtime.type_name(b.id)?)? {
                    Target::Button {
                        checkable,
                        exclusive,
                    } => {
                        let given = self.runtime.value(b.id, "checkable");
                        Target::Button {
                            checkable: checkable || given == Value::Bool(true),
                            exclusive: exclusive
                                && self.runtime.value(b.id, "autoExclusive") != Value::Bool(false),
                        }
                    }
                    other => other,
                };
                (self.runtime.value(b.id, "enabled") != Value::Bool(false))
                    .then_some((b.id, target))
            })
    }

    fn number(&self, id: ItemId, prop: &str, fallback: f64) -> f64 {
        self.runtime.value(id, prop).as_number().unwrap_or(fallback)
    }

    /// The value a slider's or dial's pointer at `local` means, from 0 to 1.
    fn fraction_at(&self, id: ItemId, slide: Slide, local: (f64, f64)) -> f64 {
        let (w, h) = self.pressed_size;
        if slide == Slide::Dial {
            // Dials turn from -140° to 140° around 12 o'clock.
            let (dx, dy) = (local.0 - w / 2., local.1 - h / 2.);
            let angle = dx.atan2(-dy).to_degrees();
            return ((angle + 140.) / 280.).clamp(0., 1.);
        }
        let vertical = self
            .runtime
            .value(id, "orientation")
            .to_text()
            .ends_with("Vertical");
        let hs = crate::controls_paint::palette(crate::controls_paint::current()).handle_size;
        let (pos, len) = if vertical { (local.1, h) } else { (local.0, w) };
        let t = ((pos - hs / 2.) / (len - hs).max(1.)).clamp(0., 1.);
        if vertical {
            1. - t
        } else {
            t
        }
    }

    /// The value of `id` at fraction `t`, snapped to its `stepSize` when it says so.
    fn value_at(&self, id: ItemId, t: f64, releasing: bool) -> f64 {
        let (from, to) = (self.number(id, "from", 0.), self.number(id, "to", 1.));
        let mut value = from + t * (to - from);
        let step = self.number(id, "stepSize", 0.);
        let snap = self.runtime.value(id, "snapMode").to_text();
        if step > 0.
            && (snap.ends_with("SnapAlways") || releasing && snap.ends_with("SnapOnRelease"))
        {
            value = from + ((value - from) / step).round() * step;
            value = value.clamp(from.min(to), from.max(to));
        }
        value
    }

    /// The pointer moved a slider's or dial's value to where it is, at `local`.
    fn slide(&mut self, id: ItemId, slide: Slide, local: (f64, f64), releasing: bool) {
        let t = self.fraction_at(id, slide, local);
        let value = self.value_at(id, t, releasing);
        let (prop, signal) = match (slide, self.part) {
            (Slide::Range, 0) => ("first.value", "first.moved"),
            (Slide::Range, _) => ("second.value", "second.moved"),
            _ => ("value", "moved"),
        };
        // A range's handles do not pass each other.
        let value = match (slide, self.part) {
            (Slide::Range, 0) => value.min(self.number(id, "second.value", 1.)),
            (Slide::Range, _) => value.max(self.number(id, "first.value", 0.)),
            _ => value,
        };
        if self.runtime.value(id, prop).as_number() != Some(value) {
            self.runtime.input(id, prop, json!(value));
            self.runtime.emit(id, signal, &[]);
        }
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
    /// scene's, on an item of `size`.
    pub fn press(
        &mut self,
        id: ItemId,
        target: Target,
        local: (f64, f64),
        size: (f64, f64),
        point: (f64, f64),
    ) {
        self.pressed = Some((id, target));
        self.pressed_size = size;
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
            Target::Button { .. } | Target::ComboBox => {
                self.runtime.input(id, "pressed", json!(true));
                self.runtime.input(id, "down", json!(true));
                self.runtime.emit(id, "pressed", &[]);
            }
            Target::Slider(slide) => {
                self.part = 0;
                if slide == Slide::Range {
                    // The handle nearer the pointer moves.
                    let t = self.fraction_at(id, slide, local);
                    let fraction = |prop: &str, fallback: f64| {
                        let (from, to) = (self.number(id, "from", 0.), self.number(id, "to", 1.));
                        let v = self.number(id, prop, fallback);
                        if (to - from).abs() < f64::EPSILON {
                            0.
                        } else {
                            (v - from) / (to - from)
                        }
                    };
                    let (a, b) = (fraction("first.value", 0.), fraction("second.value", 1.));
                    self.part = i8::from((t - b).abs() < (t - a).abs() || t > b);
                    let handle = if self.part == 0 { "first" } else { "second" };
                    self.runtime
                        .input(id, &format!("{handle}.pressed"), json!(true));
                } else {
                    self.runtime.input(id, "pressed", json!(true));
                }
                self.slide(id, slide, local, false);
            }
            Target::SpinBox => {
                let b = size.1.min(size.0 / 3.);
                self.part = if local.0 < b {
                    -1
                } else if local.0 > size.0 - b {
                    1
                } else {
                    0
                };
                if self.part != 0 {
                    let end = if self.part < 0 { "down" } else { "up" };
                    self.runtime
                        .input(id, &format!("{end}.pressed"), json!(true));
                }
            }
            Target::Tumbler => {}
            Target::Text { .. } => {
                if self.runtime.value(id, "activeFocus") != Value::Bool(true) {
                    self.runtime.focus(id);
                }
                let text = self.runtime.value(id, "text").to_text();
                let at = self
                    .text_layouts
                    .get(&id)
                    .map_or(text.chars().count(), |layout| layout.index_at(local));
                self.set_caret(id, &text, at, at);
                self.runtime.emit(id, "pressed", &[Self::mouse(local)]);
            }
        }
    }

    /// The pointer came up, over the pressed item (`inside`) or not.
    pub fn release(&mut self, doc: &SceneDocument, inside: bool, local: (f64, f64)) {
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
            Target::Button {
                checkable,
                exclusive,
            } => {
                self.runtime.input(id, "pressed", json!(false));
                self.runtime.input(id, "down", json!(false));
                self.runtime.emit(id, "released", &[]);
                if inside {
                    self.click_button(doc, id, checkable, exclusive);
                }
            }
            Target::ComboBox => {
                self.runtime.input(id, "pressed", json!(false));
                self.runtime.input(id, "down", json!(false));
                self.runtime.emit(id, "released", &[]);
                if inside {
                    self.open_combo = Some(id);
                    self.runtime.input(id, "popup.visible", json!(true));
                }
            }
            Target::Slider(slide) => {
                self.slide(id, slide, local, true);
                if slide == Slide::Range {
                    let handle = if self.part == 0 { "first" } else { "second" };
                    self.runtime
                        .input(id, &format!("{handle}.pressed"), json!(false));
                } else {
                    self.runtime.input(id, "pressed", json!(false));
                }
            }
            Target::SpinBox => {
                if self.part != 0 {
                    let end = if self.part < 0 { "down" } else { "up" };
                    self.runtime
                        .input(id, &format!("{end}.pressed"), json!(false));
                    if inside {
                        self.step_spin_box(id, self.part);
                    }
                }
            }
            Target::Tumbler => {
                if inside {
                    let count = entries(&self.runtime.value(id, "model")).len();
                    let shown = self.number(id, "visibleItemCount", 5.).max(1.) as usize;
                    let row = self.pressed_size.1 / shown as f64;
                    let offset = (local.1 / row).floor() as isize - shown as isize / 2;
                    self.turn_tumbler(id, count, offset);
                }
            }
            Target::Text { .. } => {
                self.runtime.emit(id, "released", &[Self::mouse(local)]);
            }
        }
    }

    /// A click on a button: it toggles when checkable (an exclusive one only checks, and
    /// unchecks its siblings), a tab makes its bar's `currentIndex` point at it, and it
    /// signals.
    fn click_button(&mut self, doc: &SceneDocument, id: ItemId, checkable: bool, exclusive: bool) {
        if checkable {
            let checked = self.runtime.value(id, "checked") == Value::Bool(true);
            if !(exclusive && checked) {
                self.runtime.input(id, "checked", json!(!checked));
                self.runtime.emit(id, "toggled", &[]);
            }
            let parent = doc.item(id).and_then(|item| item.parent);
            let siblings = parent
                .and_then(|p| doc.item(p))
                .map(|p| p.children.clone())
                .unwrap_or_default();
            if exclusive {
                let ty = doc.item(id).map(|i| short(&i.type_name).to_string());
                for sibling in siblings.iter().copied().filter(|s| *s != id) {
                    let same = doc.item(sibling).map(|i| short(&i.type_name).to_string()) == ty;
                    if same && self.runtime.value(sibling, "checked") == Value::Bool(true) {
                        self.runtime.input(sibling, "checked", json!(false));
                        self.runtime.emit(sibling, "toggled", &[]);
                    }
                }
            }
            let in_bar = parent
                .and_then(|p| doc.item(p))
                .is_some_and(|p| short(&p.type_name) == "TabBar");
            if let (true, Some(bar)) = (in_bar, parent) {
                if let Some(index) = siblings.iter().position(|s| *s == id) {
                    self.runtime.input(bar, "currentIndex", json!(index));
                }
            }
        }
        self.runtime.emit(id, "clicked", &[]);
        // A menu's item is triggered, and the menu closes.
        if doc
            .item(id)
            .is_some_and(|i| short(&i.type_name) == "MenuItem")
        {
            self.runtime.emit(id, "triggered", &[]);
            if let Some(menu) = self.menu_of(id) {
                self.runtime.invoke(menu, "close");
            }
        }
    }

    /// Steps a SpinBox down (`-1`) or up (`1`) by its `stepSize`, within `from` and `to`,
    /// wrapping round when it says so.
    fn step_spin_box(&mut self, id: ItemId, direction: i8) {
        let (from, to) = (self.number(id, "from", 0.), self.number(id, "to", 99.));
        let (lo, hi) = (from.min(to), from.max(to));
        let step = self.number(id, "stepSize", 1.);
        let value = self.number(id, "value", 0.);
        let mut next = value + f64::from(direction) * step;
        if self.runtime.value(id, "wrap") == Value::Bool(true) {
            if next > hi {
                next = lo;
            } else if next < lo {
                next = hi;
            }
        }
        let next = next.clamp(lo, hi);
        if next != value {
            self.runtime.input(id, "value", json!(next));
            self.runtime.emit(id, "valueModified", &[]);
        }
    }

    /// Turns a Tumbler by `offset` rows, round its `count` entries.
    fn turn_tumbler(&mut self, id: ItemId, count: usize, offset: isize) {
        if count == 0 || offset == 0 {
            return;
        }
        let current = self.number(id, "currentIndex", 0.).max(0.) as isize;
        let wrap = self.runtime.value(id, "wrap") != Value::Bool(false);
        let next = if wrap {
            (current + offset).rem_euclid(count as isize)
        } else {
            (current + offset).clamp(0, count as isize - 1)
        };
        if next != current {
            self.runtime.input(id, "currentIndex", json!(next));
        }
    }

    /// The ComboBox whose list is open, with its entries and current index.
    pub fn open_combo(&self) -> Option<(ItemId, Vec<String>, i64)> {
        let id = self.open_combo?;
        let index = self.number(id, "currentIndex", -1.) as i64;
        Some((id, entries(&self.runtime.value(id, "model")), index))
    }

    /// A press while a ComboBox's list is open: on a row it picks that entry, anywhere
    /// else it closes the list. `row` is the row pressed, if any.
    pub fn pick_combo(&mut self, row: Option<usize>) {
        let Some(id) = self.open_combo.take() else {
            return;
        };
        self.runtime.input(id, "popup.visible", json!(false));
        let Some(row) = row else { return };
        let list = entries(&self.runtime.value(id, "model"));
        let Some(text) = list.get(row) else { return };
        if self.number(id, "currentIndex", -1.) as i64 != row as i64 {
            self.runtime.input(id, "currentIndex", json!(row));
            self.runtime.input(id, "currentText", json!(text));
        }
        self.runtime.emit(id, "activated", &[json!(row)]);
    }

    /// Whether a MouseArea takes hover: only when its `hoverEnabled` is set. Buttons do
    /// on the desktop.
    fn hovers(&self, id: ItemId, target: Target) -> bool {
        match target {
            Target::MouseArea => {
                self.runtime.declared(id, "hoverEnabled")
                    && self.runtime.value(id, "hoverEnabled") == Value::Bool(true)
            }
            _ => true,
        }
    }

    /// Every item under `point` that takes hover, topmost first.
    fn hover_targets(
        &self,
        _doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
    ) -> Vec<(ItemId, Target)> {
        boxes
            .iter()
            .rev()
            .filter(|b| b.contains(point))
            .filter_map(|b| {
                let target = kind(&self.runtime.type_name(b.id)?)?;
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
                _ => self.runtime.input(id, "hovered", json!(false)),
            }
        }
        for (id, target) in entered {
            match target {
                Target::MouseArea => {
                    self.runtime.input(id, "containsMouse", json!(true));
                    self.runtime.emit(id, "entered", &[]);
                }
                _ => self.runtime.input(id, "hovered", json!(true)),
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
        if let Some((id, Target::Slider(slide))) = self.pressed {
            self.slide(id, slide, local_of(id), false);
        }
        // A drag in a text field selects from where it went down.
        if let Some((id, Target::Text { .. })) = self.pressed {
            if let Some(at) = self.text_layouts.get(&id).map(|l| l.index_at(local_of(id))) {
                let text = self.runtime.value(id, "text").to_text();
                let (anchor, _) = self.caret(id, text.chars().count());
                self.set_caret(id, &text, anchor, at);
            }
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
        _doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
        delta: (f64, f64),
        local_of: impl Fn(ItemId) -> (f64, f64),
        extent: impl Fn(ItemId) -> Option<f64>,
    ) -> bool {
        for b in boxes.iter().rev().filter(|b| b.contains(point)) {
            let Some(type_name) = self.runtime.type_name(b.id) else {
                continue;
            };
            let short = type_name.rsplit('.').next().unwrap_or(&type_name);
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
            if short == "Tumbler" {
                self.wheel_rest += delta.1;
                let steps = (self.wheel_rest / WHEEL_STEP).trunc();
                self.wheel_rest -= steps * WHEEL_STEP;
                let count = entries(&self.runtime.value(b.id, "model")).len();
                // Turning the wheel down moves on to later entries.
                self.turn_tumbler(b.id, count, -steps as isize);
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

    /// A key went down (or up) with Qt's name for it and the text it types. `command`
    /// is whether Control or Command was held. A `Keys` handler takes it first; else a
    /// focused text field edits its text.
    pub fn key(
        &mut self,
        doc: &SceneDocument,
        key: &str,
        text: &str,
        command: bool,
        pressed: bool,
    ) {
        self.key_with_shift(doc, key, text, command, false, pressed);
    }

    /// [`Play::key`], with Shift held or not: Shift with the arrows, Home and End
    /// selects. What the key asks of the clipboard, for the caller to do.
    pub fn key_with_shift(
        &mut self,
        _doc: &SceneDocument,
        key: &str,
        text: &str,
        command: bool,
        shift: bool,
        pressed: bool,
    ) -> Option<ClipboardRequest> {
        let modifiers = if command { 0x0400_0000 } else { 0 } | if shift { 0x0200_0000 } else { 0 };
        if self.runtime.key(key, text, modifiers, pressed) || !pressed {
            return None;
        }
        if command {
            let id = self.runtime.focused();
            let Some(Target::Text { .. }) = self.runtime.type_name(id).and_then(|t| kind(&t))
            else {
                return None;
            };
            return self.command_key(id, key);
        }
        if key == "Key_Escape" {
            if let Some(&popup) = self.open_popups().last() {
                if self.closes_on(popup, "CloseOnEscape") {
                    self.runtime.invoke(popup, "close");
                    return None;
                }
            }
        }
        let id = self.runtime.focused();
        let Some(Target::Text { multiline }) = self.runtime.type_name(id).and_then(|t| kind(&t))
        else {
            return None;
        };
        self.edit(id, multiline, key, text, shift);
        None
    }

    /// Control or Command with a key in a text field: select all, copy, cut, paste.
    fn command_key(&mut self, id: ItemId, key: &str) -> Option<ClipboardRequest> {
        let text = self.runtime.value(id, "text").to_text();
        let length = text.chars().count();
        let (anchor, at) = self.caret(id, length);
        let (from, to) = (anchor.min(at), anchor.max(at));
        let selected: String = text.chars().skip(from).take(to - from).collect();
        match key {
            "Key_A" => {
                self.set_caret(id, &text, 0, length);
                None
            }
            "Key_C" if !selected.is_empty() => Some(ClipboardRequest::Write(selected)),
            "Key_X" if !selected.is_empty() => {
                if self.runtime.value(id, "readOnly") != Value::Bool(true) {
                    self.edit(id, true, "Key_Delete", "", false);
                }
                Some(ClipboardRequest::Write(selected))
            }
            "Key_V" => Some(ClipboardRequest::Read),
            _ => None,
        }
    }

    /// Pastes `text` into the focused text field, over what is selected.
    pub fn paste(&mut self, text: &str) {
        let id = self.runtime.focused();
        let Some(Target::Text { multiline }) = self.runtime.type_name(id).and_then(|t| kind(&t))
        else {
            return;
        };
        let text = if multiline {
            text.to_string()
        } else {
            text.replace(['\r', '\n'], " ")
        };
        self.edit(id, multiline, "", &text, false);
    }

    /// Where the selection of field `id` (with `length` characters) starts and where
    /// the cursor is, which is where it ends: the same place when nothing is selected.
    /// Code can move both (`select()`, `cursorPosition = 3`).
    fn caret(&self, id: ItemId, length: usize) -> (usize, usize) {
        let number = |prop: &str| {
            self.runtime
                .value(id, prop)
                .as_number()
                .map(|n| (n.max(0.) as usize).min(length))
        };
        let at = match self.cursor {
            Some((field, at)) if field == id => number("cursorPosition").unwrap_or(at),
            _ if self.runtime.declared(id, "cursorPosition") => {
                number("cursorPosition").unwrap_or(length)
            }
            _ => length,
        };
        let at = at.min(length);
        match (number("selectionStart"), number("selectionEnd")) {
            (Some(start), Some(end)) if start < end && at == start => (end, at),
            (Some(start), Some(end)) if start < end && at == end => (start, at),
            (Some(start), Some(end)) if start < end => (start, end),
            _ => (at, at),
        }
    }

    /// Puts the cursor of field `id`, whose text is `text`, at `at`, selecting from
    /// `anchor`.
    fn set_caret(&mut self, id: ItemId, text: &str, anchor: usize, at: usize) {
        let (from, to) = (anchor.min(at), anchor.max(at));
        self.cursor = Some((id, at));
        let selected: String = text.chars().skip(from).take(to - from).collect();
        self.runtime.input(id, "cursorPosition", json!(at));
        self.runtime.input(id, "selectionStart", json!(from));
        self.runtime.input(id, "selectionEnd", json!(to));
        self.runtime.input(id, "selectedText", json!(selected));
    }

    /// The selected part of the focused text field, as `(field, from, to)` in
    /// characters, when something is selected.
    pub fn selection(&self) -> Option<(ItemId, usize, usize)> {
        let (id, _) = self.cursor?;
        let length = self.runtime.value(id, "text").to_text().chars().count();
        let (anchor, at) = self.caret(id, length);
        (anchor != at).then(|| (id, anchor.min(at), anchor.max(at)))
    }

    /// Records where the characters of text field `id` are, from the last frame.
    pub fn set_text_layout(&mut self, id: ItemId, layout: TextLayout) {
        self.text_layouts.insert(id, layout);
    }

    /// Edits the text of field `id` as the key does: types (over what is selected),
    /// deletes, moves the cursor (selecting, with `shift`), or (for a one-line field)
    /// accepts.
    fn edit(&mut self, id: ItemId, multiline: bool, key: &str, typed: &str, shift: bool) {
        let value = self.runtime.value(id, "text").to_text();
        let mut chars: Vec<char> = value.chars().collect();
        let (mut anchor, mut at) = self.caret(id, chars.len());
        let (from, to) = (anchor.min(at), anchor.max(at));
        let selected = from != to;
        let read_only = self.runtime.value(id, "readOnly") == Value::Bool(true);
        let mut changed = false;
        let take_selection = |chars: &mut Vec<char>, at: &mut usize| {
            chars.drain(from..to);
            *at = from;
        };
        match key {
            "Key_Left" | "Key_Right" | "Key_Home" | "Key_End" => {
                at = match key {
                    "Key_Left" if selected && !shift => from,
                    "Key_Right" if selected && !shift => to,
                    "Key_Left" => at.saturating_sub(1),
                    "Key_Right" => (at + 1).min(chars.len()),
                    "Key_Home" => 0,
                    _ => chars.len(),
                };
                if !shift {
                    anchor = at;
                }
            }
            "Key_Backspace" | "Key_Delete" if !read_only && selected => {
                take_selection(&mut chars, &mut at);
                anchor = at;
                changed = true;
            }
            "Key_Backspace" if !read_only && at > 0 => {
                chars.remove(at - 1);
                at -= 1;
                anchor = at;
                changed = true;
            }
            "Key_Delete" if !read_only && at < chars.len() => {
                chars.remove(at);
                anchor = at;
                changed = true;
            }
            "Key_Return" | "Key_Enter" if !multiline => {
                self.runtime.emit(id, "accepted", &[]);
                self.runtime.emit(id, "editingFinished", &[]);
                return;
            }
            _ if read_only => return,
            "Key_Return" | "Key_Enter" => {
                take_selection(&mut chars, &mut at);
                chars.insert(at, '\n');
                at += 1;
                anchor = at;
                changed = true;
            }
            _ => {
                let typed: Vec<char> = typed
                    .chars()
                    .filter(|c| !c.is_control() || (multiline && *c == '\n'))
                    .collect();
                let limit = self.number(id, "maximumLength", f64::INFINITY);
                if typed.is_empty() || (chars.len() - (to - from) + typed.len()) as f64 > limit {
                    return;
                }
                take_selection(&mut chars, &mut at);
                for c in typed {
                    chars.insert(at, c);
                    at += 1;
                }
                anchor = at;
                changed = true;
            }
        }
        let text: String = chars.into_iter().collect();
        if changed {
            self.runtime.input(id, "text", json!(text));
            self.runtime
                .input(id, "length", json!(text.chars().count()));
            self.runtime.emit(id, "textEdited", &[]);
        }
        self.set_caret(id, &text, anchor, at);
    }

    /// The text field with the keyboard focus and where its cursor is, to draw the cursor.
    pub fn text_cursor(&mut self, _doc: &SceneDocument) -> Option<(ItemId, usize)> {
        let id = self.runtime.focused();
        matches!(
            self.runtime.type_name(id).and_then(|t| kind(&t)),
            Some(Target::Text { .. })
        )
        .then(|| {
            let length = self.runtime.value(id, "text").to_text().chars().count();
            (id, self.caret(id, length).1)
        })
    }

    /// The pointer went down at `point` (scene units), over items drawn in `boxes`: an
    /// open ComboBox list takes it, else the topmost item that takes clicks.
    pub fn pointer_down(&mut self, doc: &SceneDocument, boxes: &[ItemBox], point: (f64, f64)) {
        if let Some((combo, entries, _)) = self.open_combo() {
            let row = boxes.iter().find(|b| b.id == combo).and_then(|b| {
                let r = b.rect;
                combo_rows((r.origin.x, r.origin.y, r.size.x, r.size.y), entries.len())
                    .iter()
                    .position(|&(x, y, w, h)| {
                        point.0 >= x && point.0 < x + w && point.1 >= y && point.1 < y + h
                    })
            });
            self.pick_combo(row);
            return;
        }
        self.runtime.set_pointer(point);
        // A press outside the popup on top closes it; a modal one (and a Drawer or a
        // Menu) keeps the press from what is under it.
        if let Some(&popup) = self.open_popups().last() {
            let inside = boxes.iter().any(|b| b.id == popup && b.contains(point));
            if !inside && self.closes_on(popup, "CloseOnPressOutside") {
                let ty = doc.item(popup).map(|i| short(&i.type_name).to_string());
                let modal = self.runtime.value(popup, "modal") == Value::Bool(true)
                    || matches!(ty.as_deref(), Some("Drawer" | "Menu"));
                self.runtime.invoke(popup, "close");
                if modal {
                    return;
                }
            }
        }
        let Some((id, target)) = self.target(doc, boxes, point) else {
            return;
        };
        let (origin, size) = boxes
            .iter()
            .find(|b| b.id == id)
            .map_or(((0., 0.), (0., 0.)), |b| {
                (
                    (b.rect.origin.x, b.rect.origin.y),
                    (b.rect.size.x, b.rect.size.y),
                )
            });
        let local = (point.0 - origin.0, point.1 - origin.1);
        self.press(id, target, local, size, point);
    }

    /// The pointer came up at `point`: the pressed item is clicked if it is still over it.
    pub fn pointer_up(&mut self, doc: &SceneDocument, boxes: &[ItemBox], point: (f64, f64)) {
        let Some(id) = self.pressed_item() else {
            return;
        };
        let pressed = boxes.iter().find(|b| b.id == id);
        let inside = pressed.is_some_and(|b| b.contains(point));
        let origin = pressed.map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
        self.release(doc, inside, (point.0 - origin.0, point.1 - origin.1));
    }

    /// The pointer moved to `point`: hover, a pressed item's moves and drags.
    pub fn pointer_move(&mut self, doc: &SceneDocument, boxes: &[ItemBox], point: (f64, f64)) {
        let local_of = |id: ItemId| {
            let origin = boxes
                .iter()
                .find(|b| b.id == id)
                .map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
            (point.0 - origin.0, point.1 - origin.1)
        };
        self.pointer_moved(doc, boxes, point, local_of);
    }

    /// The wheel turned by `delta` scene units at `point`. Whether the design took it.
    pub fn scroll(
        &mut self,
        doc: &SceneDocument,
        boxes: &[ItemBox],
        point: (f64, f64),
        delta: (f64, f64),
    ) -> bool {
        let local_of = |id: ItemId| {
            let origin = boxes
                .iter()
                .find(|b| b.id == id)
                .map_or((0., 0.), |b| (b.rect.origin.x, b.rect.origin.y));
            (point.0 - origin.0, point.1 - origin.1)
        };
        self.wheel(
            doc,
            boxes,
            point,
            delta,
            local_of,
            crate::render::view_extent,
        )
    }

    /// A key from the window, as GPUI gives it.
    /// What the key asks of the clipboard, for the caller to do.
    pub fn keystroke(
        &mut self,
        doc: &SceneDocument,
        keystroke: &gpui::Keystroke,
        pressed: bool,
    ) -> Option<ClipboardRequest> {
        let key = qt_key(&keystroke.key);
        let text = keystroke.key_char.clone().unwrap_or_default();
        let command = keystroke.modifiers.control || keystroke.modifiers.platform;
        let shift = keystroke.modifiers.shift;
        self.key_with_shift(doc, &key, &text, command, shift, pressed)
    }

    /// Does what a key asked of the clipboard (see [`Play::keystroke`]).
    pub fn use_clipboard(&mut self, request: ClipboardRequest, cx: &mut gpui::App) {
        match request {
            ClipboardRequest::Write(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text))
            }
            ClipboardRequest::Read => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.paste(&text);
                }
            }
        }
    }

    /// The item the pointer is down on, if any.
    pub fn pressed_item(&self) -> Option<ItemId> {
        self.pressed.map(|(id, _)| id)
    }

    /// What the design printed since last asked. Errors start with `error:`.
    pub fn messages(&mut self) -> Vec<String> {
        self.runtime.take_messages()
    }
}

/// What a running design draws over itself: the focused text field's cursor and an open
/// ComboBox's list.
pub fn overlay(
    play: &mut Play,
    eval: &Evaluator,
    measure: &dyn TextMeasure,
    boxes: &[ItemBox],
    zoom: f64,
) -> Vec<gpui::AnyElement> {
    let p = crate::controls_paint::palette(crate::controls_paint::current());
    let at = |x: f64, y: f64, w: f64, h: f64| {
        div()
            .absolute()
            .left(px((x * zoom) as f32))
            .top(px((y * zoom) as f32))
            .w(px((w * zoom) as f32))
            .h(px((h * zoom) as f32))
    };
    let mut out = Vec::new();
    // Where each text field's characters are, for clicks, the cursor and the selection.
    let mut layouts: Vec<(ItemId, TextLayout)> = Vec::new();
    for b in boxes {
        let Some(type_name) = play.runtime.type_name(b.id) else {
            continue;
        };
        if !matches!(kind(&type_name), Some(Target::Text { .. })) {
            continue;
        }
        let text = play.runtime.value(b.id, "text").to_text();
        // Controls draw their text at 14 px, 10 px in, centred in the first line.
        let short = short(&type_name);
        let control = matches!(short, "TextField" | "TextArea");
        let (font, left, top, height) = if control {
            let font = scene::eval::Font {
                family: None,
                pixel_size: 14.,
                bold: false,
                italic: false,
            };
            let first = if short == "TextField" {
                b.rect.size.y
            } else {
                b.rect.size.y.min(24.)
            };
            (font, 10., (first - 18.) / 2., 18.)
        } else {
            let font = eval.font(b.id);
            let height = font.line_height();
            (font, 0., 0., height)
        };
        let mut layout = TextLayout::default();
        let mut start = 0;
        for (n, line) in text.split('\n').enumerate() {
            let mut xs = vec![left];
            let mut prefix = String::new();
            for c in line.chars() {
                prefix.push(c);
                xs.push(left + measure.measure(&prefix, &font, None).x);
            }
            layout
                .lines
                .push((start, top + n as f64 * height, height, xs));
            start += line.chars().count() + 1;
        }
        layouts.push((b.id, layout));
    }
    let focused = play.text_cursor(eval.document());
    let selection = play.selection();
    for (id, layout) in &layouts {
        let Some(b) = boxes.iter().find(|b| b.id == *id) else {
            continue;
        };
        if let Some((_, from, to)) = selection.filter(|(field, ..)| field == id) {
            for (start, top, height, xs) in &layout.lines {
                let end = start + xs.len() - 1;
                let (a, z) = (from.max(*start), to.min(end));
                if a >= z && !(from <= *start && to > end) {
                    continue;
                }
                let x0 = xs[a.saturating_sub(*start).min(xs.len() - 1)];
                // A selection that runs past the end of a line shows a little of it.
                let x1 = if to > end {
                    xs[xs.len() - 1] + 4.
                } else {
                    xs[(z - start).min(xs.len() - 1)]
                };
                out.push(
                    at(
                        b.rect.origin.x + x0,
                        b.rect.origin.y + top,
                        x1 - x0,
                        *height,
                    )
                    .bg(crate::render::hsla(scene::Rgba {
                        a: 0.35,
                        ..p.accent
                    }))
                    .into_any_element(),
                );
            }
        }
        if let Some((_, cursor)) = focused.filter(|(field, _)| field == id) {
            if let Some((x, top, height)) = layout.place(cursor) {
                out.push(
                    at(b.rect.origin.x + x, b.rect.origin.y + top, 0., height)
                        .w(px(1.5))
                        .bg(crate::render::hsla(p.text))
                        .into_any_element(),
                );
            }
        }
    }
    for (id, layout) in layouts {
        play.set_text_layout(id, layout);
    }
    if let Some((id, entries, current)) = play.open_combo() {
        if let Some(b) = boxes.iter().find(|b| b.id == id) {
            let r = b.rect;
            let rows = combo_rows((r.origin.x, r.origin.y, r.size.x, r.size.y), entries.len());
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
pub fn qt_key(key: &str) -> String {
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
    use super::*;

    pub(super) fn load(text: &str) -> SceneDocument {
        SceneDocument::from_qml(text).unwrap().document
    }

    pub(super) fn id(doc: &SceneDocument, name: &str) -> ItemId {
        doc.find_by_name(name).unwrap().id
    }

    pub(super) fn quiet(play: &mut Play) {
        let lines = play.messages();
        assert!(lines.is_empty(), "{lines:#?}");
    }

    pub(super) fn click(
        play: &mut Play,
        doc: &SceneDocument,
        item: ItemId,
        local: (f64, f64),
        size: (f64, f64),
    ) {
        let target = kind(&doc.item(item).unwrap().type_name).unwrap();
        let target = match target {
            Target::Button { checkable, .. } => Target::Button {
                checkable,
                exclusive: button(&doc.item(item).unwrap().type_name).unwrap().1,
            },
            other => other,
        };
        play.press(item, target, local, size, local);
        play.release(doc, true, local);
    }

    #[test]
    fn sliders_dials_and_spin_boxes_follow_the_pointer() {
        let doc = load(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 400
    property int moves: 0
    property int modified: 0

    Slider { id: slider; from: 0; to: 100; width: 200; height: 40; onMoved: root.moves += 1 }
    Slider { id: stepped; from: 0; to: 10; stepSize: 1; snapMode: Slider.SnapAlways; width: 200; height: 40 }
    RangeSlider { id: range; from: 0; to: 10; first.value: 2; second.value: 8; width: 200; height: 40 }
    Dial { id: dial; from: 0; to: 1; width: 100; height: 100 }
    SpinBox { id: spin; from: 0; to: 3; value: 2; width: 150; height: 40; onValueModified: root.modified += 1 }
    Text { id: label; text: "at " + slider.value }
}
"#,
        );
        let mut play = Play::new(&doc, None);
        quiet(&mut play);
        let hs = crate::controls_paint::palette(crate::controls_paint::current()).handle_size;
        let (root, slider) = (doc.root(), id(&doc, "slider"));
        // The middle of the groove is half way.
        click(&mut play, &doc, slider, (100., 20.), (200., 40.));
        assert_eq!(play.runtime.value(slider, "value"), Value::Number(50.));
        assert_eq!(
            play.runtime.value(id(&doc, "label"), "text"),
            Value::String("at 50".into())
        );
        assert_eq!(play.runtime.value(root, "moves"), Value::Number(1.));
        // A drag moves it on; past the end it stops at `to`.
        let target = Target::Slider(Slide::Slider);
        play.press(slider, target, (100., 20.), (200., 40.), (100., 20.));
        assert_eq!(play.runtime.value(slider, "pressed"), Value::Bool(true));
        play.pointer_moved(&doc, &[], (500., 20.), |_| (500., 20.));
        assert_eq!(play.runtime.value(slider, "value"), Value::Number(100.));
        play.release(&doc, false, (500., 20.));
        assert_eq!(play.runtime.value(slider, "pressed"), Value::Bool(false));

        let stepped = id(&doc, "stepped");
        let x = hs / 2. + (200. - hs) * 0.33;
        click(&mut play, &doc, stepped, (x, 20.), (200., 40.));
        assert_eq!(play.runtime.value(stepped, "value"), Value::Number(3.));

        // The nearer handle of a range moves, and not past the other.
        let range = id(&doc, "range");
        click(
            &mut play,
            &doc,
            range,
            (hs / 2. + (200. - hs) * 0.9, 20.),
            (200., 40.),
        );
        assert_eq!(
            play.runtime
                .value(range, "second.value")
                .as_number()
                .map(f64::round),
            Some(9.)
        );
        assert_eq!(play.runtime.value(range, "first.value"), Value::Number(2.));

        // A dial's top is half way round.
        let dial = id(&doc, "dial");
        click(&mut play, &doc, dial, (50., 0.), (100., 100.));
        assert_eq!(play.runtime.value(dial, "value"), Value::Number(0.5));

        // A spin box steps from its ends, within its range.
        let spin = id(&doc, "spin");
        click(&mut play, &doc, spin, (145., 20.), (150., 40.));
        click(&mut play, &doc, spin, (145., 20.), (150., 40.));
        assert_eq!(play.runtime.value(spin, "value"), Value::Number(3.));
        click(&mut play, &doc, spin, (5., 20.), (150., 40.));
        assert_eq!(play.runtime.value(spin, "value"), Value::Number(2.));
        assert_eq!(play.runtime.value(root, "modified"), Value::Number(2.));
        quiet(&mut play);
    }

    #[test]
    fn tabs_radios_combo_boxes_and_tumblers_pick() {
        let doc = load(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 400
    property string picked: ""

    TabBar {
        id: bar
        TabButton { id: one; text: "One" }
        TabButton { id: two; text: "Two" }
    }
    Column {
        RadioButton { id: a; checked: true }
        RadioButton { id: b }
    }
    ComboBox {
        id: combo
        model: ["Red", "Green", "Blue"]
        onActivated: root.picked = combo.model[index]
    }
    Tumbler { id: tumbler; model: 10; visibleItemCount: 5; width: 60; height: 200 }
}
"#,
        );
        let mut play = Play::new(&doc, None);
        quiet(&mut play);
        let (bar, two) = (id(&doc, "bar"), id(&doc, "two"));
        click(&mut play, &doc, two, (5., 5.), (100., 40.));
        assert_eq!(play.runtime.value(bar, "currentIndex"), Value::Number(1.));

        let (a, b) = (id(&doc, "a"), id(&doc, "b"));
        click(&mut play, &doc, b, (5., 5.), (100., 40.));
        assert_eq!(play.runtime.value(b, "checked"), Value::Bool(true));
        assert_eq!(play.runtime.value(a, "checked"), Value::Bool(false));
        // A checked radio button stays checked when clicked again.
        click(&mut play, &doc, b, (5., 5.), (100., 40.));
        assert_eq!(play.runtime.value(b, "checked"), Value::Bool(true));

        let combo = id(&doc, "combo");
        click(&mut play, &doc, combo, (5., 5.), (140., 40.));
        let (open, entries, _) = play.open_combo().expect("open");
        assert_eq!((open, entries.len()), (combo, 3));
        play.pick_combo(Some(2));
        assert!(play.open_combo().is_none());
        assert_eq!(play.runtime.value(combo, "currentIndex"), Value::Number(2.));
        assert_eq!(
            play.runtime.value(doc.root(), "picked"),
            Value::String("Blue".into())
        );
        // A press away from the list closes it and picks nothing.
        click(&mut play, &doc, combo, (5., 5.), (140., 40.));
        play.pick_combo(None);
        assert!(play.open_combo().is_none());
        assert_eq!(play.runtime.value(combo, "currentIndex"), Value::Number(2.));

        // A click on the row below the middle turns a tumbler on by one.
        let tumbler = id(&doc, "tumbler");
        click(&mut play, &doc, tumbler, (30., 130.), (60., 200.));
        assert_eq!(
            play.runtime.value(tumbler, "currentIndex"),
            Value::Number(1.)
        );
        quiet(&mut play);
    }

    #[test]
    fn text_fields_take_typing() {
        let doc = load(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 400
    property string sent: ""

    TextField { id: field; text: "ab"; onAccepted: root.sent = text }
    TextArea { id: area }
    Text { id: echo; text: field.text.toUpperCase() }
}
"#,
        );
        let mut play = Play::new(&doc, None);
        quiet(&mut play);
        let (field, area) = (id(&doc, "field"), id(&doc, "area"));
        click(&mut play, &doc, field, (5., 5.), (200., 40.));
        assert_eq!(play.runtime.focused(), field);
        for (key, text) in [
            ("Key_C", "c"),
            ("Key_Left", ""),
            ("Key_Left", ""),
            ("Key_X", "x"),
        ] {
            play.key(&doc, key, text, false, true);
        }
        assert_eq!(
            play.runtime.value(field, "text"),
            Value::String("axbc".into())
        );
        play.key(&doc, "Key_Backspace", "", false, true);
        play.key(&doc, "Key_End", "", false, true);
        play.key(&doc, "Key_Backspace", "", false, true);
        assert_eq!(
            play.runtime.value(field, "text"),
            Value::String("ab".into())
        );
        assert_eq!(
            play.runtime.value(id(&doc, "echo"), "text"),
            Value::String("AB".into())
        );
        // A shortcut types nothing.
        play.key(&doc, "Key_A", "a", true, true);
        play.key(&doc, "Key_Return", "", false, true);
        assert_eq!(
            play.runtime.value(doc.root(), "sent"),
            Value::String("ab".into())
        );

        click(&mut play, &doc, area, (5., 5.), (200., 100.));
        for (key, text) in [("Key_H", "h"), ("Key_Return", ""), ("Key_I", "i")] {
            play.key(&doc, key, text, false, true);
        }
        assert_eq!(
            play.runtime.value(area, "text"),
            Value::String("h\ni".into())
        );
        assert_eq!(play.text_cursor(&doc), Some((area, 3)));
        quiet(&mut play);
    }
}

#[cfg(test)]
mod popup_tests {
    use super::tests::{click, id, load, quiet};
    use super::*;

    #[test]
    fn popups_dialogs_and_menus_open_and_close() {
        let doc = SceneDocument::from_qml(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 300
    property string log: ""

    Button { id: opener; onClicked: dialog.open() }

    Dialog {
        id: dialog
        width: 200
        height: 100
        onOpened: root.log += "opened "
        onAccepted: root.log += "accepted "
        onClosed: root.log += "closed "
        Button { id: ok; onClicked: dialog.accept() }
    }

    Menu {
        id: menu
        MenuItem { id: copy; text: "Copy"; onTriggered: root.log += "copy " }
    }

    Drawer { id: drawer; width: 120 }
}
"#,
        )
        .unwrap()
        .document;
        let mut play = Play::new(&doc, None);
        let running = play.document();
        let id = |name: &str| running.find_by_name(name).unwrap().id;
        let (root, dialog, ok, menu, copy, drawer) = (
            running.root(),
            id("dialog"),
            id("ok"),
            id("menu"),
            id("copy"),
            id("drawer"),
        );
        assert!(play.messages().is_empty());
        assert_eq!(play.runtime.value(dialog, "visible"), Value::Bool(false));
        play.runtime.emit(id("opener"), "clicked", &[]);
        assert_eq!(play.runtime.value(dialog, "visible"), Value::Bool(true));
        assert_eq!(play.open_popups(), [dialog]);
        let button = Target::Button {
            checkable: false,
            exclusive: false,
        };
        play.press(ok, button, (1., 1.), (50., 30.), (1., 1.));
        play.release(&running, true, (1., 1.));
        assert_eq!(play.runtime.value(dialog, "visible"), Value::Bool(false));

        // A menu item triggers and closes its menu.
        play.runtime.invoke(menu, "popup");
        assert_eq!(play.runtime.value(menu, "visible"), Value::Bool(true));
        play.press(copy, button, (1., 1.), (50., 30.), (1., 1.));
        play.release(&running, true, (1., 1.));
        assert_eq!(play.runtime.value(menu, "visible"), Value::Bool(false));

        // Escape closes a drawer, which fills its edge.
        play.runtime.invoke(drawer, "open");
        assert_eq!(play.runtime.value(drawer, "height"), Value::Number(300.));
        assert_eq!(play.runtime.value(drawer, "x"), Value::Number(0.));
        play.key(&running, "Key_Escape", "", false, true);
        assert_eq!(play.runtime.value(drawer, "visible"), Value::Bool(false));
        assert!(play.messages().is_empty());
        assert_eq!(
            play.runtime.value(root, "log"),
            Value::String("opened accepted closed copy ".into())
        );
    }

    #[test]
    fn text_is_selected_by_keys_drags_and_code() {
        let doc = load(
            r#"import QtQuick
import QtQuick.Controls

Rectangle {
    id: root
    width: 400
    height: 400
    property string picked: field.selectedText

    TextField { id: field; text: "hello world" }
    Button { id: all; onClicked: field.selectAll() }
}
"#,
        );
        let mut play = Play::new(&doc, None);
        quiet(&mut play);
        let (field, all) = (id(&doc, "field"), id(&doc, "all"));
        let text = |play: &Play| play.runtime.value(field, "text").to_text();
        click(&mut play, &doc, field, (5., 5.), (200., 40.));
        // Shift and the arrows select; typing replaces the selection.
        for _ in 0..5 {
            play.key_with_shift(&doc, "Key_Left", "", false, true, true);
        }
        assert_eq!(play.selection(), Some((field, 6, 11)));
        assert_eq!(
            play.runtime.value(doc.root(), "picked"),
            Value::String("world".into())
        );
        play.key(&doc, "Key_T", "t", false, true);
        assert_eq!(text(&play), "hello t");
        assert_eq!(play.selection(), None);
        // Select all, then copy and cut.
        play.key(&doc, "Key_A", "a", true, true);
        assert_eq!(
            play.key_with_shift(&doc, "Key_C", "c", true, false, true),
            Some(ClipboardRequest::Write("hello t".into()))
        );
        assert_eq!(
            play.key_with_shift(&doc, "Key_X", "x", true, false, true),
            Some(ClipboardRequest::Write("hello t".into()))
        );
        assert_eq!(text(&play), "");
        play.paste("one two");
        assert_eq!(text(&play), "one two");
        // A press puts the cursor where it is, and a drag selects from there.
        let layout = TextLayout {
            lines: vec![(0, 0., 18., (0..=7).map(|n| 10. + n as f64 * 8.).collect())],
        };
        play.set_text_layout(field, layout);
        play.press(
            field,
            Target::Text { multiline: false },
            (19., 5.),
            (200., 40.),
            (19., 5.),
        );
        assert_eq!(play.text_cursor(&doc), Some((field, 1)));
        play.pointer_moved(&doc, &[], (43., 5.), |_| (43., 5.));
        assert_eq!(play.selection(), Some((field, 1, 4)));
        play.release(&doc, true, (43., 5.));
        play.key(&doc, "Key_Backspace", "", false, true);
        assert_eq!(text(&play), "otwo");
        // Code selects too.
        click(&mut play, &doc, all, (5., 5.), (100., 40.));
        assert_eq!(play.selection(), Some((field, 0, 4)));
        quiet(&mut play);
    }
}
