use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::annotation::{Annotation, FileAnnotation};
use crate::effect::DesignEffect;
use crate::qml::QmlSource;
use crate::{
    value::Expr, Connection, CustomProperty, ItemId, PropName, PropValue, StateId, Timeline,
    TimelineId, Transition, TransitionId, TypeInfo, TypeName, TypeRegistry,
};

/// One item in the scene, such as a Rectangle or a Text.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: ItemId,
    pub type_name: TypeName,
    /// QML-style id, unique in the document.
    pub name: String,
    pub parent: Option<ItemId>,
    /// Order is z-order and layout order.
    pub children: Vec<ItemId>,
    /// Base values only. An absent property falls back to the type default. Sorted so
    /// files diff cleanly and equality does not depend on edit order.
    pub props: BTreeMap<PropName, PropValue>,
    /// `property` declarations, in file order. See [`crate::CustomProperty`].
    pub custom: Vec<CustomProperty>,
    /// The `Connections` objects inside this item, in file order.
    pub connections: Vec<Connection>,
    /// Editor-only flags, saved in the file's Designer block.
    pub editor: EditorFlags,
    /// Review comments on the item, saved in the file's Designer block.
    pub annotation: Option<Annotation>,
    /// Design effects: blurs and shadows, written as a `DesignEffect` object.
    pub effect: Option<DesignEffect>,
}

/// How the editor treats an item, without changing what the QML does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditorFlags {
    /// The item and its children cannot be selected or moved on the canvas.
    pub locked: bool,
    /// The item and its children are not drawn on the canvas.
    pub hidden: bool,
}

impl Item {
    /// A detached item with a fresh id and no properties set.
    pub fn new(type_name: impl Into<TypeName>, name: impl Into<String>) -> Self {
        Self {
            id: ItemId::new(),
            type_name: type_name.into(),
            name: name.into(),
            parent: None,
            children: Vec::new(),
            props: BTreeMap::new(),
            custom: Vec::new(),
            connections: Vec::new(),
            editor: EditorFlags::default(),
            annotation: None,
            effect: None,
        }
    }

    pub fn with_prop(mut self, name: impl Into<PropName>, value: PropValue) -> Self {
        self.props.insert(name.into(), value);
        self
    }
}

/// The type of an independent set of states with its own transitions.
pub const STATE_GROUP: &str = "StateGroup";

/// A named state whose overrides replace base values while it is active, like QML's
/// `State { PropertyChanges { ... } }`.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub id: StateId,
    pub name: String,
    /// A condition that applies the state automatically. The first state whose `when` is
    /// true wins.
    pub when: Option<Expr>,
    /// The state this one builds on: its overrides apply too, unless this state overrides
    /// the same property.
    pub extend: Option<StateId>,
    pub overrides: BTreeMap<(ItemId, PropName), PropValue>,
    /// The `StateGroup` item the state belongs to; `None` for the root's own states.
    pub group: Option<ItemId>,
}

impl State {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: StateId::new(),
            name: name.into(),
            when: None,
            extend: None,
            overrides: BTreeMap::new(),
            group: None,
        }
    }

    /// A new state in `group`.
    pub fn in_group(name: impl Into<String>, group: Option<ItemId>) -> Self {
        Self {
            group,
            ..Self::new(name)
        }
    }
}

/// The scene document: a flat arena of items with parent and child links, plus states.
///
/// Read it freely; change it only through [`SceneDocument::apply`] and friends, so every
/// change has an inverse.
#[derive(Clone, Debug)]
pub struct SceneDocument {
    pub(crate) items: HashMap<ItemId, Item>,
    pub(crate) root: ItemId,
    /// Ordered. The base state is implicit (`None` wherever a state is optional).
    pub(crate) states: Vec<State>,
    /// The state the scene starts in, written as the root's `state` property. `None` is
    /// base.
    pub(crate) default_state: Option<StateId>,
    /// Ordered, like QML's `transitions` list.
    pub(crate) transitions: Vec<Transition>,
    /// Keyframe timelines, written as `Timeline` objects in the root.
    pub(crate) timelines: Vec<Timeline>,
    pub(crate) types: Arc<TypeRegistry>,
    /// Bumped once per committed edit, undo or redo.
    pub(crate) revision: u64,
    /// How the file it was loaded from was laid out, so saving can write it back in place.
    pub(crate) qml: Arc<QmlSource>,
    /// Modules imported by edits since loading, such as `QtQuick.Layouts` when a layout is
    /// added. Written after the file's own imports.
    pub(crate) imports: Vec<String>,
    /// Review comments on the whole file and its review status.
    pub(crate) file_annotation: FileAnnotation,
    /// Values from outside the file that bindings can read by dotted name, such as design
    /// tokens (`Brand.colors.primary`). Editor context, not content: never saved or compared.
    pub(crate) globals: Arc<HashMap<String, PropValue>>,
    /// List models from outside the file, by the name a view's `model` uses, such as the
    /// placeholder data in `dummydata`. Editor context like `globals`.
    pub(crate) models: Arc<HashMap<String, Vec<crate::list_model::ListElement>>>,
}

/// Documents are equal when their content is: the type registry, revision and file
/// layout are ignored.
impl PartialEq for SceneDocument {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
            && self.items == other.items
            && self.states == other.states
            && self.default_state == other.default_state
            && self.transitions == other.transitions
            && self.timelines == other.timelines
            && self.imports == other.imports
            && self.file_annotation == other.file_annotation
    }
}

impl SceneDocument {
    /// A document holding only a root item. Panics if `root_type` is not a built-in type.
    pub fn new(root_type: &str, root_name: &str) -> Self {
        Self::with_types(
            Arc::new(TypeRegistry::builtin()),
            Item::new(root_type, root_name),
        )
    }

    /// A document holding only `root`. The root's parent and children are cleared.
    pub fn with_types(types: Arc<TypeRegistry>, mut root: Item) -> Self {
        assert!(
            types.get(&root.type_name).is_some(),
            "unknown root type {}",
            root.type_name
        );
        root.parent = None;
        root.children.clear();
        let id = root.id;
        Self {
            items: HashMap::from([(id, root)]),
            root: id,
            states: Vec::new(),
            default_state: None,
            transitions: Vec::new(),
            timelines: Vec::new(),
            types,
            revision: 0,
            qml: Arc::default(),
            imports: Vec::new(),
            file_annotation: FileAnnotation::default(),
            globals: Arc::default(),
            models: Arc::default(),
        }
    }

    /// Sets the values bindings can read by dotted name, such as design tokens.
    pub fn set_globals(&mut self, globals: Arc<HashMap<String, PropValue>>) {
        self.globals = globals;
    }

    /// Sets the list models from outside the file, by name.
    pub fn set_models(
        &mut self,
        models: Arc<HashMap<String, Vec<crate::list_model::ListElement>>>,
    ) {
        self.models = models;
    }

    pub fn models(&self) -> &Arc<HashMap<String, Vec<crate::list_model::ListElement>>> {
        &self.models
    }

    /// Every value from outside the file.
    pub fn globals(&self) -> &Arc<HashMap<String, PropValue>> {
        &self.globals
    }

    /// The value of a dotted name from outside the file, if set.
    pub fn global(&self, name: &str) -> Option<&PropValue> {
        self.globals.get(name)
    }

    /// Whether some global's name starts with `prefix` followed by a dot.
    pub fn has_global_prefix(&self, prefix: &str) -> bool {
        self.globals.keys().any(|key| {
            key.len() > prefix.len()
                && key.starts_with(prefix)
                && key.as_bytes()[prefix.len()] == b'.'
        })
    }

    pub fn root(&self) -> ItemId {
        self.root
    }

    /// Review comments on the whole file and its review status.
    pub fn file_annotation(&self) -> &FileAnnotation {
        &self.file_annotation
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn bump_revision(&mut self) {
        self.revision += 1;
    }

    pub fn types(&self) -> &TypeRegistry {
        &self.types
    }

    /// The type registry, to read other text with the same types.
    pub fn types_arc(&self) -> Arc<TypeRegistry> {
        self.types.clone()
    }

    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.items.get(&id)
    }

    pub fn contains(&self, id: ItemId) -> bool {
        self.items.contains_key(&id)
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.values()
    }

    pub fn type_info(&self, id: ItemId) -> Option<&TypeInfo> {
        self.types.get(&self.item(id)?.type_name)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&Item> {
        self.items.values().find(|item| item.name == name)
    }

    pub fn states(&self) -> &[State] {
        &self.states
    }

    pub fn state(&self, id: StateId) -> Option<&State> {
        self.states.iter().find(|state| state.id == id)
    }

    pub fn state_index(&self, id: StateId) -> Option<usize> {
        self.states.iter().position(|state| state.id == id)
    }

    /// The root's state called `name`.
    pub fn find_state(&self, name: &str) -> Option<&State> {
        self.find_state_in(None, name)
    }

    /// The state called `name` in `group`, or among the root's states for `None`.
    pub fn find_state_in(&self, group: Option<ItemId>, name: &str) -> Option<&State> {
        self.states
            .iter()
            .find(|state| state.group == group && state.name == name)
    }

    /// The states of `group`, or the root's own for `None`, in order.
    pub fn states_in(&self, group: Option<ItemId>) -> impl Iterator<Item = &State> {
        self.states.iter().filter(move |state| state.group == group)
    }

    /// The transitions of `group`, or the root's own for `None`, in order.
    pub fn transitions_in(&self, group: Option<ItemId>) -> impl Iterator<Item = &Transition> {
        self.transitions
            .iter()
            .filter(move |transition| transition.group == group)
    }

    /// The `StateGroup` items, in tree order.
    pub fn state_groups(&self) -> Vec<ItemId> {
        self.flatten()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                self.item(*id)
                    .is_some_and(|item| item.type_name == STATE_GROUP)
            })
            .collect()
    }

    /// The state the scene starts in. `None` is base.
    pub fn default_state(&self) -> Option<StateId> {
        self.default_state
    }

    /// `state` and the states it extends, nearest first. Stops at a cycle, which
    /// validation never lets in.
    pub fn state_chain(&self, state: Option<StateId>) -> Vec<StateId> {
        let mut chain = Vec::new();
        let mut current = state;
        while let Some(id) = current {
            if chain.contains(&id) || self.state(id).is_none() {
                break;
            }
            chain.push(id);
            current = self.state(id).and_then(|state| state.extend);
        }
        chain
    }

    /// The states that extend `id` directly.
    pub fn extended_by(&self, id: StateId) -> impl Iterator<Item = &State> {
        self.states
            .iter()
            .filter(move |state| state.extend == Some(id))
    }

    /// A state name not yet in use in any group: `base`, or `base` followed by a number.
    pub fn unique_state_name(&self, base: &str) -> String {
        let used = |name: &str| self.states.iter().any(|state| state.name == name);
        if !used(base) {
            return base.to_string();
        }
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit());
        (1..)
            .map(|n| format!("{stem}{n}"))
            .find(|name| !used(name))
            .expect("unbounded range")
    }

    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    pub fn transition(&self, id: TransitionId) -> Option<&Transition> {
        self.transitions.iter().find(|t| t.id == id)
    }

    pub fn transition_index(&self, id: TransitionId) -> Option<usize> {
        self.transitions.iter().position(|t| t.id == id)
    }

    /// Whether `name` is used as a QML id by an item, a transition, a timeline or a
    /// timeline animation.
    pub fn name_in_use(&self, name: &str) -> bool {
        self.find_by_name(name).is_some()
            || self
                .transitions
                .iter()
                .any(|t| t.name.as_deref() == Some(name))
            || self.timelines.iter().any(|t| t.names().any(|n| n == name))
            || self.items().any(|item| {
                item.connections
                    .iter()
                    .any(|c| c.name.as_deref() == Some(name))
            })
    }

    /// The custom property `name` declared on `id`, if any.
    pub fn custom_property(&self, id: ItemId, name: &str) -> Option<&CustomProperty> {
        self.item(id)?.custom.iter().find(|p| p.name == name)
    }

    /// Every connection with the item that owns it, in tree order.
    pub fn connections(&self) -> Vec<(ItemId, &Connection)> {
        self.flatten()
            .into_iter()
            .filter_map(|(id, _)| self.item(id))
            .flat_map(|item| item.connections.iter().map(move |c| (item.id, c)))
            .collect()
    }

    pub fn timelines(&self) -> &[Timeline] {
        &self.timelines
    }

    pub fn timeline(&self, id: TimelineId) -> Option<&Timeline> {
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_index(&self, id: TimelineId) -> Option<usize> {
        self.timelines.iter().position(|t| t.id == id)
    }

    /// The value `timeline` gives `prop` of `id` at `frame`, if the timeline exists, is
    /// enabled and animates that property.
    pub fn animated_value(
        &self,
        timeline: TimelineId,
        frame: f64,
        id: ItemId,
        prop: &str,
    ) -> Option<PropValue> {
        let timeline = self.timeline(timeline).filter(|t| t.enabled)?;
        timeline.value_at(id, prop, frame)
    }

    /// Every property any state overrides, as (item, property) in tree order: what a new
    /// transition animates.
    pub fn changed_properties(&self, states: &[StateId]) -> Vec<(ItemId, PropName)> {
        let order: HashMap<ItemId, usize> = self
            .flatten()
            .into_iter()
            .enumerate()
            .map(|(index, (id, _))| (id, index))
            .collect();
        let mut out: Vec<(ItemId, PropName)> = Vec::new();
        for state in &self.states {
            if !states.is_empty() && !states.contains(&state.id) {
                continue;
            }
            for key in state.overrides.keys() {
                if self.contains(key.0) && !out.contains(key) {
                    out.push(key.clone());
                }
            }
        }
        let props_rank = |(id, prop): &(ItemId, PropName)| {
            self.type_info(*id)
                .and_then(|info| info.props.iter().position(|spec| spec.name == prop))
                .unwrap_or(usize::MAX)
        };
        out.sort_by_key(|key| {
            (
                order.get(&key.0).copied().unwrap_or(usize::MAX),
                props_rank(key),
            )
        });
        out
    }

    /// Index of `id` among its parent's children.
    pub fn index_in_parent(&self, id: ItemId) -> Option<usize> {
        let parent = self.item(self.item(id)?.parent?)?;
        parent.children.iter().position(|child| *child == id)
    }

    /// Whether `ancestor` is `id` or one of its ancestors.
    pub fn is_ancestor_or_self(&self, ancestor: ItemId, id: ItemId) -> bool {
        let mut current = Some(id);
        while let Some(cur) = current {
            if cur == ancestor {
                return true;
            }
            current = self.item(cur).and_then(|item| item.parent);
        }
        false
    }

    /// `id` and all its descendants, depth first, parents before children.
    pub fn subtree_ids(&self, id: ItemId) -> Vec<ItemId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(item) = self.item(cur) {
                out.push(cur);
                stack.extend(item.children.iter().rev());
            }
        }
        out
    }

    /// Every item with its depth below the root, in tree order: the navigator's rows.
    pub fn flatten(&self) -> Vec<(ItemId, usize)> {
        let mut out = Vec::with_capacity(self.items.len());
        let mut stack = vec![(self.root, 0)];
        while let Some((cur, depth)) = stack.pop() {
            if let Some(item) = self.item(cur) {
                out.push((cur, depth));
                stack.extend(item.children.iter().rev().map(|child| (*child, depth + 1)));
            }
        }
        out
    }

    /// The value a panel should show: the state's override if present, else the base
    /// value, else the type default. `None` if the item or property does not exist.
    ///
    /// This is the only path panels use to read property values.
    pub fn resolve(&self, id: ItemId, prop: &str, state: Option<StateId>) -> Option<PropValue> {
        let item = self.item(id)?;
        let key = (id, prop.to_string());
        for state in self.state_chain(state) {
            if let Some(value) = self.state(state).and_then(|s| s.overrides.get(&key)) {
                return Some(value.clone());
            }
        }
        if let Some(value) = item.props.get(prop) {
            return Some(value.clone());
        }
        Some(self.types.get(&item.type_name)?.prop(prop)?.default.clone())
    }

    /// The state the value shown in `state` comes from when it is inherited from a state
    /// that `state` extends, rather than set in `state` itself or taken from base.
    pub fn inherited_from(
        &self,
        id: ItemId,
        prop: &str,
        state: Option<StateId>,
    ) -> Option<StateId> {
        let key = (id, prop.to_string());
        self.state_chain(state)
            .into_iter()
            .skip(1)
            .find(|s| {
                self.state(*s)
                    .is_some_and(|s| s.overrides.contains_key(&key))
            })
            .filter(|_| !self.is_set(id, prop, state))
    }

    /// Whether the property is set in this editing context (base or a state), rather than
    /// inherited from the base value or the type default.
    pub fn is_set(&self, id: ItemId, prop: &str, state: Option<StateId>) -> bool {
        match state {
            Some(state) => self
                .state(state)
                .is_some_and(|state| state.overrides.contains_key(&(id, prop.to_string()))),
            None => self
                .item(id)
                .is_some_and(|item| item.props.contains_key(prop)),
        }
    }

    /// `base`, or `base` followed by the smallest number that makes it unique, as a valid
    /// QML id. For naming new items.
    pub fn unique_name(&self, base: &str) -> String {
        let mut base: String = base
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        base = base
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string();
        match base.chars().next() {
            None => base = "item".into(),
            Some(first) if first.is_ascii_uppercase() => {
                base.replace_range(..1, &first.to_ascii_lowercase().to_string());
            }
            Some(first) if first.is_ascii_digit() => base.insert(0, '_'),
            _ => {}
        }
        (1..)
            .map(|n| format!("{base}{n}"))
            .find(|name| !self.name_in_use(name))
            .expect("unbounded range")
    }
}

/// Whether `name` is a valid QML id: a lowercase letter or underscore, then letters,
/// digits or underscores.
pub(crate) fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
