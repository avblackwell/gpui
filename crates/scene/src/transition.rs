//! Transitions: how property changes animate when the scene moves from one state to
//! another, like QML's `Transition { from; to; PropertyAnimation { ... } }`.

use crate::{ItemId, PropName, StateId, TransitionId};

/// Which states a transition's `from` or `to` matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateMatch {
    /// `"*"`: every state, including base.
    Any,
    /// A list of states. `None` is the base state, written as `""`.
    States(Vec<Option<StateId>>),
}

impl StateMatch {
    pub fn matches(&self, state: Option<StateId>) -> bool {
        match self {
            StateMatch::Any => true,
            StateMatch::States(states) => states.contains(&state),
        }
    }

    /// The named states it lists, not counting base.
    pub fn named_states(&self) -> impl Iterator<Item = StateId> + '_ {
        let states = match self {
            StateMatch::Any => &[][..],
            StateMatch::States(states) => states.as_slice(),
        };
        states.iter().filter_map(|state| *state)
    }

    pub fn refers_to(&self, state: StateId) -> bool {
        self.named_states().any(|s| s == state)
    }

    /// Adds `state` to the list if it is not there, else takes it out. An empty list
    /// becomes [`StateMatch::Any`].
    pub fn toggled(&self, state: Option<StateId>) -> StateMatch {
        let mut states = match self {
            StateMatch::Any => Vec::new(),
            StateMatch::States(states) => states.clone(),
        };
        match states.iter().position(|s| *s == state) {
            Some(index) => {
                states.remove(index);
            }
            None => states.push(state),
        }
        if states.is_empty() {
            StateMatch::Any
        } else {
            StateMatch::States(states)
        }
    }

    /// Without `state`. A list left empty becomes [`StateMatch::Any`].
    pub fn without(&self, state: StateId) -> StateMatch {
        match self {
            StateMatch::Any => StateMatch::Any,
            StateMatch::States(states) => {
                let rest: Vec<_> = states
                    .iter()
                    .copied()
                    .filter(|s| *s != Some(state))
                    .collect();
                if rest.is_empty() {
                    StateMatch::Any
                } else {
                    StateMatch::States(rest)
                }
            }
        }
    }
}

/// The QML animation type a bar is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationKind {
    Property,
    Number,
    Color,
}

impl AnimationKind {
    pub fn qml_name(self) -> &'static str {
        match self {
            AnimationKind::Property => "PropertyAnimation",
            AnimationKind::Number => "NumberAnimation",
            AnimationKind::Color => "ColorAnimation",
        }
    }

    pub fn from_qml_name(name: &str) -> Option<Self> {
        Some(match name {
            "PropertyAnimation" => AnimationKind::Property,
            "NumberAnimation" => AnimationKind::Number,
            "ColorAnimation" => AnimationKind::Color,
            _ => return None,
        })
    }
}

/// How an animation's progress follows time.
#[derive(Clone, Debug, PartialEq)]
pub enum Easing {
    /// `easing.type: Easing.<name>`, such as `Linear` or `InOutQuad`.
    Type(String),
    /// `easing.bezierCurve: [x1, y1, x2, y2, ..., 1, 1]`, as Qt Design Studio's curve
    /// editor writes it.
    Bezier(Vec<f64>),
}

impl Default for Easing {
    fn default() -> Self {
        Easing::Type("Linear".into())
    }
}

impl Easing {
    /// Easing types offered in the Transitions view.
    pub const PRESETS: &'static [&'static str] = &[
        "Linear",
        "InQuad",
        "OutQuad",
        "InOutQuad",
        "InCubic",
        "OutCubic",
        "InOutCubic",
        "OutBack",
        "OutBounce",
        "OutElastic",
    ];

    pub fn label(&self) -> String {
        match self {
            Easing::Type(name) => name.clone(),
            Easing::Bezier(_) => "Custom curve".into(),
        }
    }
}

/// One animated property in a transition: a bar in the Transitions view.
#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub kind: AnimationKind,
    /// The animated item, or `None` for every item whose property changes. May refer to a
    /// deleted item, which comes back on undo; such animations are not written.
    pub target: Option<ItemId>,
    /// The animated property, or empty for every property that changes.
    pub property: PropName,
    /// Milliseconds after the transition starts.
    pub delay: u32,
    /// Milliseconds.
    pub duration: u32,
    pub easing: Easing,
}

impl Animation {
    /// QML's default duration.
    pub const DEFAULT_DURATION: u32 = 250;

    pub fn new(target: ItemId, property: impl Into<PropName>) -> Self {
        Self {
            kind: AnimationKind::Property,
            target: Some(target),
            property: property.into(),
            delay: 0,
            duration: Self::DEFAULT_DURATION,
            easing: Easing::default(),
        }
    }

    pub fn end(&self) -> u32 {
        self.delay.saturating_add(self.duration)
    }
}

/// A transition between states.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub id: TransitionId,
    /// The QML `id`, if it has one. It shares the namespace of item ids.
    pub name: Option<String>,
    pub from: StateMatch,
    pub to: StateMatch,
    pub reversible: bool,
    pub animations: Vec<Animation>,
    /// The `StateGroup` item the transition belongs to; `None` for the root's own.
    pub group: Option<crate::ItemId>,
}

impl Transition {
    pub fn new(name: Option<String>) -> Self {
        Self {
            id: TransitionId::new(),
            name,
            from: StateMatch::Any,
            to: StateMatch::Any,
            reversible: false,
            animations: Vec::new(),
            group: None,
        }
    }

    /// When the last animation ends, in milliseconds.
    pub fn duration(&self) -> u32 {
        self.animations
            .iter()
            .map(Animation::end)
            .max()
            .unwrap_or(0)
    }

    pub fn refers_to_state(&self, state: StateId) -> bool {
        self.from.refers_to(state) || self.to.refers_to(state)
    }
}
