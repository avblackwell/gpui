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
}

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

    /// The pointer went down on `id` at `local`, in its own coordinates.
    pub fn press(&mut self, id: ItemId, target: Target, local: (f64, f64)) {
        self.pressed = Some((id, target));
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
        match target {
            Target::MouseArea => {
                self.runtime.input(id, "pressed", json!(false));
                self.runtime.input(id, "containsPress", json!(false));
                self.runtime.emit(id, "released", &[Self::mouse(local)]);
                if inside {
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
