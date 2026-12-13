use std::fmt;

use uuid::Uuid;

/// Namespace for ids derived from QML names, so a file always loads with the same ids.
const QML_NAMESPACE: Uuid = Uuid::from_u128(0x5c3e_8f0a_6b1d_4f7e_9a2c_d40e_71b8_93f5);

/// Stable identity of an item. Survives moves, deletes (via undo) and saving. A loaded
/// item's id is derived from its QML id, see [`ItemId::from_qml_id`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(Uuid);

/// Stable identity of a state.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StateId(Uuid);

/// Stable identity of a timeline.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimelineId(Uuid);

/// Stable identity of a signal connection.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionId(Uuid);

/// Stable identity of a transition.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TransitionId(Uuid);

macro_rules! impl_id {
    ($ty:ident, $prefix:literal) => {
        impl $ty {
            /// A new random id.
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            pub fn as_uuid(&self) -> Uuid {
                self.0
            }

            pub fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }
        }

        impl Default for $ty {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                // The first 8 hex digits are enough to tell ids apart in logs and test output.
                write!(f, "{}({})", $prefix, &self.0.simple().to_string()[..8])
            }
        }

        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

impl_id!(ItemId, "Item");
impl_id!(StateId, "State");
impl_id!(TransitionId, "Transition");
impl_id!(TimelineId, "Timeline");
impl_id!(ConnectionId, "Connection");

impl ConnectionId {
    /// The id of the `index`th `Connections` object in the item named `owner`, so a file
    /// always loads with the same ids.
    pub fn from_qml(owner: &str, index: usize) -> Self {
        Self(Uuid::new_v5(
            &QML_NAMESPACE,
            format!("connection:{owner}:{index}").as_bytes(),
        ))
    }
}

impl ItemId {
    /// The id of the item whose QML id is `name`: the same name always gives the same id.
    pub fn from_qml_id(name: &str) -> Self {
        Self(Uuid::new_v5(
            &QML_NAMESPACE,
            format!("item:{name}").as_bytes(),
        ))
    }
}

impl StateId {
    /// The id of the state named `name`: the same name always gives the same id.
    pub fn from_qml_name(name: &str) -> Self {
        Self(Uuid::new_v5(
            &QML_NAMESPACE,
            format!("state:{name}").as_bytes(),
        ))
    }
}

impl TransitionId {
    /// The id of a transition read from a file: its QML id if it has one, else its place
    /// in the list. The same file always gives the same ids.
    pub fn from_qml(name: Option<&str>, index: usize) -> Self {
        let key = match name {
            Some(name) => format!("transition:{name}"),
            None => format!("transition#{index}"),
        };
        Self(Uuid::new_v5(&QML_NAMESPACE, key.as_bytes()))
    }
}

impl TimelineId {
    /// The id of a timeline read from a file: its QML id if it has one, else its place
    /// among the root's timelines.
    pub fn from_qml(name: Option<&str>, index: usize) -> Self {
        let key = match name {
            Some(name) => format!("timeline:{name}"),
            None => format!("timeline#{index}"),
        };
        Self(Uuid::new_v5(&QML_NAMESPACE, key.as_bytes()))
    }
}
