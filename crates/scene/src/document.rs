use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::qml::QmlSource;
use crate::{value::Expr, ItemId, PropName, PropValue, StateId, TypeInfo, TypeName, TypeRegistry};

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
        }
    }

    pub fn with_prop(mut self, name: impl Into<PropName>, value: PropValue) -> Self {
        self.props.insert(name.into(), value);
        self
    }
}

/// A named state whose overrides replace base values while it is active, like QML's
/// `State { PropertyChanges { ... } }`.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub id: StateId,
    pub name: String,
    pub when: Option<Expr>,
    pub overrides: BTreeMap<(ItemId, PropName), PropValue>,
}

impl State {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: StateId::new(),
            name: name.into(),
            when: None,
            overrides: BTreeMap::new(),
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
    pub(crate) types: Arc<TypeRegistry>,
    /// Bumped once per committed edit, undo or redo.
    pub(crate) revision: u64,
    /// How the file it was loaded from was laid out, so saving can write it back in place.
    pub(crate) qml: Arc<QmlSource>,
}

/// Documents are equal when their content is: the type registry, revision and file
/// layout are ignored.
impl PartialEq for SceneDocument {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root && self.items == other.items && self.states == other.states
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
            types,
            revision: 0,
            qml: Arc::default(),
        }
    }

    pub fn root(&self) -> ItemId {
        self.root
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

    pub(crate) fn state_index(&self, id: StateId) -> Option<usize> {
        self.states.iter().position(|state| state.id == id)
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
        if let Some(state) = state.and_then(|state| self.state(state)) {
            if let Some(value) = state.overrides.get(&(id, prop.to_string())) {
                return Some(value.clone());
            }
        }
        if let Some(value) = item.props.get(prop) {
            return Some(value.clone());
        }
        Some(self.types.get(&item.type_name)?.prop(prop)?.default.clone())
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
            .find(|name| self.find_by_name(name).is_none())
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
