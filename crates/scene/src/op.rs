//! Primitive reversible operations: the only way a [`SceneDocument`] changes.

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use crate::annotation::{Annotation, FileAnnotation};
use crate::document::{is_valid_name, EditorFlags, Item, SceneDocument, State};
use crate::effect::DesignEffect;
use crate::value::Expr;
use crate::{
    Connection, CustomProperty, ItemId, PropName, PropValue, StateId, Timeline, TimelineId,
    Transition, TransitionId,
};

/// A detached item together with its descendants and the state overrides that refer to
/// them, so a removed subtree can be put back exactly.
#[derive(Clone, Debug, PartialEq)]
pub struct Subtree {
    /// The subtree's root first, then its descendants. Parent and child links inside the
    /// subtree must be consistent; the root's `parent` is set on insert.
    pub items: Vec<Item>,
    pub overrides: Vec<(StateId, ItemId, PropName, PropValue)>,
}

impl Subtree {
    /// A single new item with no children.
    pub fn single(mut item: Item) -> Self {
        item.children.clear();
        Self {
            items: vec![item],
            overrides: Vec::new(),
        }
    }

    pub fn root(&self) -> Option<&Item> {
        self.items.first()
    }
}

/// A primitive edit. Applying one returns its inverse.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    InsertItem {
        subtree: Subtree,
        parent: ItemId,
        index: usize,
    },
    /// Removes the item and its whole subtree. The inverse captures all of it.
    RemoveItem {
        id: ItemId,
    },
    /// `index` is the position among `new_parent`'s children after the item is taken out
    /// of its old parent.
    MoveItem {
        id: ItemId,
        new_parent: ItemId,
        index: usize,
    },
    /// Sets or, with `value: None`, unsets a base value (`state: None`) or a state override.
    SetProp {
        id: ItemId,
        state: Option<StateId>,
        prop: PropName,
        value: Option<PropValue>,
    },
    RenameItem {
        id: ItemId,
        name: String,
    },
    AddState {
        state: State,
        index: usize,
    },
    /// Removes a state. Fails while another state extends it, it is the default state or
    /// a transition names it: clear those first.
    RemoveState {
        id: StateId,
    },
    /// Changes a state's name, `when` condition and the state it extends. Overrides are
    /// edited with [`Op::SetProp`].
    EditState {
        id: StateId,
        name: String,
        when: Option<Expr>,
        extend: Option<StateId>,
    },
    /// Moves a state to `index` in the list, which matters for `when`: the first true
    /// state wins.
    MoveState {
        id: StateId,
        index: usize,
    },
    /// Sets the state the scene starts in. `None` is base.
    SetDefaultState {
        state: Option<StateId>,
    },
    AddTransition {
        transition: Transition,
        index: usize,
    },
    RemoveTransition {
        id: TransitionId,
    },
    /// Replaces the transition with the same id.
    SetTransition {
        transition: Transition,
    },
    AddTimeline {
        timeline: Timeline,
        index: usize,
    },
    RemoveTimeline {
        id: TimelineId,
    },
    /// Replaces the timeline with the same id: its settings, animations and keyframes.
    SetTimeline {
        timeline: Timeline,
    },
    /// Imports a module, such as `QtQuick.Layouts`, that the file does not import yet.
    AddImport {
        module: String,
    },
    /// Removes an import added by [`Op::AddImport`]. Imports read from the file stay.
    RemoveImport {
        module: String,
    },
    /// Replaces the file's header: the text before the root object, with its imports.
    /// `None` is the header new files start with.
    SetHeader {
        header: Option<String>,
    },
    /// Replaces an item's custom property declarations.
    SetCustomProperties {
        id: ItemId,
        properties: Vec<CustomProperty>,
    },
    /// Replaces the `Connections` objects inside an item.
    SetConnections {
        id: ItemId,
        connections: Vec<Connection>,
    },
    /// Sets an item's editor-only flags: locked against selection on the canvas, and
    /// hidden in the editor. They are saved in the file's Designer block.
    SetEditorFlags {
        id: ItemId,
        flags: EditorFlags,
    },
    /// Sets or removes an item's design effects.
    SetDesignEffect {
        id: ItemId,
        effect: Option<DesignEffect>,
    },
    /// Sets or removes a PathView's `path: Path { ... }`.
    SetViewPath {
        id: ItemId,
        path: Option<crate::view_path::ViewPath>,
    },
    /// Sets or removes a Rectangle's `gradient: Gradient { ... }`. Stops are kept in the
    /// order given, each with its position and color as expression source.
    SetGradient {
        id: ItemId,
        gradient: Option<crate::eval::Gradient>,
    },
    /// Sets the elements of a ListModel, or sets or removes a view's inline
    /// `model: ListModel { ... }`. Values are expression source.
    SetListElements {
        id: ItemId,
        elements: Option<Vec<crate::list_model::ListElement>>,
    },
    /// Sets or removes a view's `delegate` object, given as QML source.
    SetDelegate {
        id: ItemId,
        source: Option<String>,
    },
    /// Sets or removes an item's annotation.
    SetAnnotation {
        id: ItemId,
        annotation: Option<Annotation>,
    },
    /// Replaces the file's annotation and review status.
    SetFileAnnotation {
        annotation: FileAnnotation,
    },
    /// Sets or removes a binding the model keeps as text, such as `anchors.left:
    /// parent.left` or `anchors.margins: 8`. `name` is the dotted property name and
    /// `value` the expression's source.
    SetFileBinding {
        id: ItemId,
        name: String,
        value: Option<String>,
    },
    /// Replaces the whole document, as when its QML is edited as text. Item ids derive from
    /// QML ids, so items that keep their id stay the same item.
    ReplaceDocument {
        document: Box<SceneDocument>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpError {
    MissingItem(ItemId),
    MissingState(StateId),
    MissingTransition(TransitionId),
    MissingTimeline(TimelineId),
    /// A state cannot be removed while something refers to it.
    StateInUse(String),
    /// A state cannot extend itself, directly or through others.
    ExtendCycle,
    /// The root item cannot be removed or moved.
    RootItem,
    /// A move would put an item inside itself.
    Cycle,
    DuplicateId,
    DuplicateName(String),
    InvalidName(String),
    IndexOutOfRange {
        index: usize,
        len: usize,
    },
    UnknownType(String),
    UnknownProp {
        type_name: String,
        prop: String,
    },
    WrongKind {
        prop: String,
    },
    InvalidSubtree,
    /// The module is already imported.
    DuplicateImport(String),
    /// No import of the module was added by an edit.
    MissingImport(String),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::MissingItem(id) => write!(f, "no item {id:?}"),
            OpError::MissingState(id) => write!(f, "no state {id:?}"),
            OpError::MissingTransition(id) => write!(f, "no transition {id:?}"),
            OpError::MissingTimeline(id) => write!(f, "no timeline {id:?}"),
            OpError::StateInUse(name) => write!(
                f,
                "the state \"{name}\" is the default state, extended by another state or \
                 used by a transition"
            ),
            OpError::ExtendCycle => write!(f, "a state cannot extend itself"),
            OpError::RootItem => write!(f, "the root item cannot be removed or moved"),
            OpError::Cycle => write!(f, "an item cannot be moved inside itself"),
            OpError::DuplicateId => write!(f, "an id is already in use"),
            OpError::DuplicateName(name) => write!(f, "the name \"{name}\" is already in use"),
            OpError::InvalidName(name) => write!(
                f,
                "\"{name}\" is not a valid id: start with a lowercase letter or underscore, \
                 then use letters, digits or underscores"
            ),
            OpError::IndexOutOfRange { index, len } => {
                write!(f, "index {index} is out of range for {len} children")
            }
            OpError::UnknownType(name) => write!(f, "unknown type {name}"),
            OpError::UnknownProp { type_name, prop } => {
                write!(f, "{type_name} has no property {prop}")
            }
            OpError::WrongKind { prop } => write!(f, "wrong kind of value for {prop}"),
            OpError::InvalidSubtree => write!(f, "inconsistent subtree"),
            OpError::DuplicateImport(module) => write!(f, "{module} is already imported"),
            OpError::MissingImport(module) => write!(f, "no added import of {module}"),
        }
    }
}

impl std::error::Error for OpError {}

/// What a batch of ops changed, for change notification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    /// Items that were inserted, removed, moved, renamed or had a property set, plus
    /// parents whose child lists changed.
    pub touched: BTreeSet<ItemId>,
    /// The tree shape changed: rows in the navigator need rebuilding.
    pub structure_changed: bool,
    /// States were added, removed, edited or reordered, or the default state changed.
    pub states_changed: bool,
    /// Transitions were added, removed or edited.
    pub transitions_changed: bool,
    /// Timelines were added, removed or edited.
    pub timelines_changed: bool,
    /// Imports were added or removed.
    pub imports_changed: bool,
    /// Custom properties or connections were edited.
    pub logic_changed: bool,
    /// The file's annotation or review status changed.
    pub annotations_changed: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.touched.is_empty()
            && !self.structure_changed
            && !self.states_changed
            && !self.transitions_changed
            && !self.timelines_changed
            && !self.imports_changed
            && !self.logic_changed
            && !self.annotations_changed
    }

    pub fn extend(&mut self, other: Changes) {
        self.touched.extend(other.touched);
        self.structure_changed |= other.structure_changed;
        self.states_changed |= other.states_changed;
        self.transitions_changed |= other.transitions_changed;
        self.timelines_changed |= other.timelines_changed;
        self.imports_changed |= other.imports_changed;
        self.annotations_changed |= other.annotations_changed;
        self.logic_changed |= other.logic_changed;
    }

    /// Records what `op` touches. Call it for both an op and its inverse, so a removal
    /// also counts the subtree its inverse captured.
    pub(crate) fn record(&mut self, op: &Op) {
        match op {
            Op::InsertItem {
                subtree, parent, ..
            } => {
                self.touched.insert(*parent);
                self.touched
                    .extend(subtree.items.iter().map(|item| item.id));
                self.structure_changed = true;
            }
            Op::RemoveItem { id } => {
                self.touched.insert(*id);
                self.structure_changed = true;
            }
            Op::MoveItem { id, new_parent, .. } => {
                self.touched.insert(*id);
                self.touched.insert(*new_parent);
                self.structure_changed = true;
            }
            Op::SetProp { id, .. } | Op::RenameItem { id, .. } => {
                self.touched.insert(*id);
            }
            Op::AddState { state, .. } => {
                self.touched
                    .extend(state.overrides.keys().map(|(id, _)| *id));
                self.states_changed = true;
            }
            Op::RemoveState { .. }
            | Op::EditState { .. }
            | Op::MoveState { .. }
            | Op::SetDefaultState { .. } => self.states_changed = true,
            Op::AddTransition { .. } | Op::RemoveTransition { .. } | Op::SetTransition { .. } => {
                self.transitions_changed = true
            }
            Op::AddTimeline { timeline, .. } | Op::SetTimeline { timeline } => {
                // Animated values on the canvas change with the keyframes.
                self.touched.extend(timeline.targets());
                self.timelines_changed = true
            }
            Op::RemoveTimeline { .. } => self.timelines_changed = true,
            Op::AddImport { .. } | Op::RemoveImport { .. } | Op::SetHeader { .. } => {
                self.imports_changed = true
            }
            Op::SetCustomProperties { id, .. } | Op::SetConnections { id, .. } => {
                self.touched.insert(*id);
                self.logic_changed = true;
            }
            Op::SetFileAnnotation { .. } => self.annotations_changed = true,
            Op::SetEditorFlags { id, .. }
            | Op::SetFileBinding { id, .. }
            | Op::SetAnnotation { id, .. }
            | Op::SetDesignEffect { id, .. }
            | Op::SetGradient { id, .. }
            | Op::SetViewPath { id, .. }
            | Op::SetListElements { id, .. }
            | Op::SetDelegate { id, .. } => {
                self.touched.insert(*id);
            }
            Op::ReplaceDocument { document } => {
                self.touched.extend(document.items().map(|item| item.id));
                self.structure_changed = true;
                self.states_changed = true;
                self.transitions_changed = true;
                self.timelines_changed = true;
                self.logic_changed = true;
                self.annotations_changed = true;
            }
        }
    }
}

/// The result of applying a batch of ops: what to replay for redo and undo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    pub ops: Vec<Op>,
    /// Inverses in application order. Undo applies them in reverse.
    pub inverses: Vec<Op>,
    pub changes: Changes,
}

impl Applied {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Undoes the batch.
    pub fn revert(self, doc: &mut SceneDocument) -> Changes {
        let reverted = doc
            .apply_all(self.inverses.into_iter().rev())
            .expect("inverse ops always apply to the document they came from");
        reverted.changes
    }
}

/// An open, all-or-nothing batch of ops. See [`SceneDocument::transaction`].
pub struct Transaction<'a> {
    doc: &'a mut SceneDocument,
    applied: Applied,
}

impl Transaction<'_> {
    /// Applies `op` now, so later ops and reads see its effect.
    pub fn apply(&mut self, op: Op) -> Result<(), OpError> {
        let inverse = self.doc.apply(op.clone())?;
        self.applied.changes.record(&op);
        self.applied.changes.record(&inverse);
        self.applied.ops.push(op);
        self.applied.inverses.push(inverse);
        Ok(())
    }

    /// The document with the ops applied so far.
    pub fn doc(&self) -> &SceneDocument {
        self.doc
    }
}

impl SceneDocument {
    /// Applies one op and returns its inverse. The op is fully validated first, so on
    /// error the document is unchanged.
    pub fn apply(&mut self, op: Op) -> Result<Op, OpError> {
        self.validate(&op)?;
        Ok(self.apply_unchecked(op))
    }

    /// Applies ops in order, all or nothing: if one fails, the ones before it are undone
    /// and the error is returned.
    pub fn apply_all(&mut self, ops: impl IntoIterator<Item = Op>) -> Result<Applied, OpError> {
        self.transaction(|tx| ops.into_iter().try_for_each(|op| tx.apply(op)))
            .map(|((), applied)| applied)
    }

    /// Runs `f` as one all-or-nothing transaction. `f` applies ops through the
    /// [`Transaction`] and can read the document between them. If `f` returns an error,
    /// every op it applied is undone.
    pub fn transaction<R>(
        &mut self,
        f: impl FnOnce(&mut Transaction) -> Result<R, OpError>,
    ) -> Result<(R, Applied), OpError> {
        let mut tx = Transaction {
            doc: self,
            applied: Applied::default(),
        };
        match f(&mut tx) {
            Ok(result) => Ok((result, tx.applied)),
            Err(err) => {
                let Transaction { doc, applied } = tx;
                applied.revert(doc);
                Err(err)
            }
        }
    }

    fn check_item(&self, id: ItemId) -> Result<&Item, OpError> {
        self.item(id).ok_or(OpError::MissingItem(id))
    }

    fn check_prop(
        &self,
        item: &Item,
        prop: &str,
        value: Option<&PropValue>,
    ) -> Result<(), OpError> {
        let info = self
            .types
            .get(&item.type_name)
            .ok_or_else(|| OpError::UnknownType(item.type_name.clone()))?;
        let spec = info.prop(prop).ok_or_else(|| OpError::UnknownProp {
            type_name: item.type_name.clone(),
            prop: prop.to_string(),
        })?;
        match value {
            Some(value) if !spec.kind.accepts(value) => Err(OpError::WrongKind {
                prop: prop.to_string(),
            }),
            _ => Ok(()),
        }
    }

    fn check_name_free(&self, name: &str, except: Option<ItemId>) -> Result<(), OpError> {
        if !is_valid_name(name) {
            return Err(OpError::InvalidName(name.to_string()));
        }
        if self
            .transitions
            .iter()
            .any(|t| t.name.as_deref() == Some(name))
            || self.timelines.iter().any(|t| t.names().any(|n| n == name))
        {
            return Err(OpError::DuplicateName(name.to_string()));
        }
        match self.find_by_name(name) {
            Some(existing) if Some(existing.id) != except => {
                Err(OpError::DuplicateName(name.to_string()))
            }
            _ => Ok(()),
        }
    }

    fn check_state_name(
        &self,
        name: &str,
        group: Option<ItemId>,
        except: Option<StateId>,
    ) -> Result<(), OpError> {
        if name.trim().is_empty() || name.contains(',') || name == "*" {
            return Err(OpError::InvalidName(name.to_string()));
        }
        match self.find_state_in(group, name) {
            Some(existing) if Some(existing.id) != except => {
                Err(OpError::DuplicateName(name.to_string()))
            }
            _ => Ok(()),
        }
    }

    /// Whether `state` extending `extend` would make a cycle.
    fn check_extend(&self, state: StateId, extend: Option<StateId>) -> Result<(), OpError> {
        let Some(extend) = extend else { return Ok(()) };
        self.state(extend).ok_or(OpError::MissingState(extend))?;
        if self.state_chain(Some(extend)).contains(&state) {
            return Err(OpError::ExtendCycle);
        }
        Ok(())
    }

    fn check_transition(
        &self,
        transition: &Transition,
        except: Option<TransitionId>,
    ) -> Result<(), OpError> {
        if let Some(name) = &transition.name {
            if !is_valid_name(name) {
                return Err(OpError::InvalidName(name.clone()));
            }
            let taken = self.find_by_name(name).is_some()
                || self
                    .transitions
                    .iter()
                    .any(|t| t.name.as_deref() == Some(name) && Some(t.id) != except)
                || self.timelines.iter().any(|t| t.names().any(|n| n == name));
            if taken {
                return Err(OpError::DuplicateName(name.clone()));
            }
        }
        for state in transition
            .from
            .named_states()
            .chain(transition.to.named_states())
        {
            self.state(state).ok_or(OpError::MissingState(state))?;
        }
        Ok(())
    }

    fn check_timeline(&self, timeline: &Timeline) -> Result<(), OpError> {
        let mut seen = std::collections::HashSet::new();
        for name in timeline.names() {
            if !is_valid_name(name) {
                return Err(OpError::InvalidName(name.to_string()));
            }
            let taken = !seen.insert(name)
                || self.find_by_name(name).is_some()
                || self
                    .transitions
                    .iter()
                    .any(|t| t.name.as_deref() == Some(name))
                || self
                    .timelines
                    .iter()
                    .any(|t| t.id != timeline.id && t.names().any(|n| n == name));
            if taken {
                return Err(OpError::DuplicateName(name.to_string()));
            }
        }
        let states = timeline
            .animations
            .iter()
            .filter_map(|a| a.finished_state)
            .chain(timeline.states.iter().map(|(state, _)| *state));
        for state in states {
            self.state(state).ok_or(OpError::MissingState(state))?;
        }
        Ok(())
    }

    fn validate(&self, op: &Op) -> Result<(), OpError> {
        match op {
            Op::InsertItem {
                subtree,
                parent,
                index,
            } => {
                let len = self.check_item(*parent)?.children.len();
                if *index > len {
                    return Err(OpError::IndexOutOfRange { index: *index, len });
                }
                let root = subtree.root().ok_or(OpError::InvalidSubtree)?;
                let ids: HashSet<ItemId> = subtree.items.iter().map(|item| item.id).collect();
                if ids.len() != subtree.items.len() {
                    return Err(OpError::DuplicateId);
                }
                let mut names = HashSet::new();
                for item in &subtree.items {
                    if self.contains(item.id) {
                        return Err(OpError::DuplicateId);
                    }
                    if self.types.get(&item.type_name).is_none() {
                        return Err(OpError::UnknownType(item.type_name.clone()));
                    }
                    self.check_name_free(&item.name, None)?;
                    if !names.insert(item.name.as_str()) {
                        return Err(OpError::DuplicateName(item.name.clone()));
                    }
                    if item.id != root.id {
                        // Every descendant hangs off an item in the subtree, which lists it.
                        let parent = item.parent.ok_or(OpError::InvalidSubtree)?;
                        let listed = subtree
                            .items
                            .iter()
                            .find(|p| p.id == parent)
                            .is_some_and(|p| p.children.contains(&item.id));
                        if !listed {
                            return Err(OpError::InvalidSubtree);
                        }
                    }
                    for child in &item.children {
                        let child_item = subtree.items.iter().find(|c| c.id == *child);
                        if child_item.is_none_or(|c| c.parent != Some(item.id) || c.id == root.id) {
                            return Err(OpError::InvalidSubtree);
                        }
                    }
                    for (prop, value) in &item.props {
                        self.check_prop(item, prop, Some(value))?;
                    }
                }
                let mut override_keys = HashSet::new();
                for (state, id, prop, value) in &subtree.overrides {
                    self.state(*state).ok_or(OpError::MissingState(*state))?;
                    let item = subtree
                        .items
                        .iter()
                        .find(|item| item.id == *id)
                        .ok_or(OpError::InvalidSubtree)?;
                    self.check_prop(item, prop, Some(value))?;
                    if !override_keys.insert((*state, *id, prop.as_str())) {
                        return Err(OpError::InvalidSubtree);
                    }
                }
                Ok(())
            }
            Op::RemoveItem { id } => {
                self.check_item(*id)?;
                if *id == self.root {
                    return Err(OpError::RootItem);
                }
                // A state group goes only once its states and transitions are gone.
                let removed = self.subtree_ids(*id);
                let grouped = |group: Option<ItemId>| group.is_some_and(|g| removed.contains(&g));
                if let Some(state) = self.states.iter().find(|s| grouped(s.group)) {
                    return Err(OpError::StateInUse(state.name.clone()));
                }
                if self.transitions.iter().any(|t| grouped(t.group)) {
                    return Err(OpError::StateInUse("a transition".into()));
                }
                Ok(())
            }
            Op::MoveItem {
                id,
                new_parent,
                index,
            } => {
                let item = self.check_item(*id)?;
                let parent = self.check_item(*new_parent)?;
                if *id == self.root {
                    return Err(OpError::RootItem);
                }
                if self.is_ancestor_or_self(*id, *new_parent) {
                    return Err(OpError::Cycle);
                }
                let len = parent.children.len() - usize::from(item.parent == Some(*new_parent));
                if *index > len {
                    return Err(OpError::IndexOutOfRange { index: *index, len });
                }
                Ok(())
            }
            Op::SetProp {
                id,
                state,
                prop,
                value,
            } => {
                let item = self.check_item(*id)?;
                if let Some(state) = state {
                    self.state(*state).ok_or(OpError::MissingState(*state))?;
                }
                self.check_prop(item, prop, value.as_ref())
            }
            Op::RenameItem { id, name } => {
                self.check_item(*id)?;
                self.check_name_free(name, Some(*id))
            }
            Op::AddState { state, index } => {
                if *index > self.states.len() {
                    return Err(OpError::IndexOutOfRange {
                        index: *index,
                        len: self.states.len(),
                    });
                }
                if self.state(state.id).is_some() {
                    return Err(OpError::DuplicateId);
                }
                if let Some(group) = state.group {
                    self.check_item(group)?;
                }
                self.check_state_name(&state.name, state.group, None)?;
                if let Some(extend) = state.extend {
                    self.state(extend).ok_or(OpError::MissingState(extend))?;
                }
                for ((id, prop), value) in &state.overrides {
                    let item = self.check_item(*id)?;
                    self.check_prop(item, prop, Some(value))?;
                }
                Ok(())
            }
            Op::RemoveState { id } => {
                let state = self.state(*id).ok_or(OpError::MissingState(*id))?;
                let in_use = self.default_state == Some(*id)
                    || self.extended_by(*id).next().is_some()
                    || self.transitions.iter().any(|t| t.refers_to_state(*id))
                    || self.timelines.iter().any(|t| t.refers_to_state(*id));
                if in_use {
                    return Err(OpError::StateInUse(state.name.clone()));
                }
                Ok(())
            }
            Op::EditState {
                id, name, extend, ..
            } => {
                let group = self.state(*id).ok_or(OpError::MissingState(*id))?.group;
                self.check_state_name(name, group, Some(*id))?;
                self.check_extend(*id, *extend)
            }
            Op::MoveState { id, index } => {
                self.state(*id).ok_or(OpError::MissingState(*id))?;
                if *index >= self.states.len() {
                    return Err(OpError::IndexOutOfRange {
                        index: *index,
                        len: self.states.len(),
                    });
                }
                Ok(())
            }
            Op::SetDefaultState { state } => {
                if let Some(state) = state {
                    self.state(*state).ok_or(OpError::MissingState(*state))?;
                }
                Ok(())
            }
            Op::AddTransition { transition, index } => {
                if *index > self.transitions.len() {
                    return Err(OpError::IndexOutOfRange {
                        index: *index,
                        len: self.transitions.len(),
                    });
                }
                if self.transition(transition.id).is_some() {
                    return Err(OpError::DuplicateId);
                }
                self.check_transition(transition, None)
            }
            Op::RemoveTransition { id } => {
                self.transition(*id)
                    .ok_or(OpError::MissingTransition(*id))?;
                Ok(())
            }
            Op::SetTransition { transition } => {
                self.transition(transition.id)
                    .ok_or(OpError::MissingTransition(transition.id))?;
                self.check_transition(transition, Some(transition.id))
            }
            Op::AddTimeline { timeline, index } => {
                if *index > self.timelines.len() {
                    return Err(OpError::IndexOutOfRange {
                        index: *index,
                        len: self.timelines.len(),
                    });
                }
                if self.timeline(timeline.id).is_some() {
                    return Err(OpError::DuplicateId);
                }
                self.check_timeline(timeline)
            }
            Op::RemoveTimeline { id } => {
                self.timeline(*id).ok_or(OpError::MissingTimeline(*id))?;
                Ok(())
            }
            Op::SetTimeline { timeline } => {
                self.timeline(timeline.id)
                    .ok_or(OpError::MissingTimeline(timeline.id))?;
                self.check_timeline(timeline)
            }
            Op::AddImport { module } => {
                if !is_valid_module(module) {
                    return Err(OpError::InvalidName(module.clone()));
                }
                if self.has_import(module) {
                    return Err(OpError::DuplicateImport(module.clone()));
                }
                Ok(())
            }
            Op::RemoveImport { module } => {
                if !self.imports.contains(module) {
                    return Err(OpError::MissingImport(module.clone()));
                }
                Ok(())
            }
            Op::SetHeader { .. } => Ok(()),
            Op::SetCustomProperties { id, properties } => {
                let item = self.check_item(*id)?;
                let info = self.types.get(&item.type_name);
                let mut seen = std::collections::HashSet::new();
                for p in properties {
                    let valid = p
                        .name
                        .starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                        && p.name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                        && !p.type_name.trim().is_empty();
                    if !valid {
                        return Err(OpError::InvalidName(p.name.clone()));
                    }
                    if !seen.insert(p.name.as_str())
                        || info.is_some_and(|info| info.prop(&p.name).is_some())
                    {
                        return Err(OpError::DuplicateName(p.name.clone()));
                    }
                }
                Ok(())
            }
            Op::ReplaceDocument { .. } => Ok(()),
            Op::SetEditorFlags { id, .. } | Op::SetAnnotation { id, .. } => {
                self.check_item(*id).map(|_| ())
            }
            Op::SetDesignEffect { id, effect } => {
                self.check_item(*id)?;
                let bad = effect.as_ref().is_some_and(|e| {
                    let numbers = [e.layer_blur, e.background_blur].into_iter().chain(
                        e.shadows
                            .iter()
                            .flat_map(|s| [s.blur, s.offset_x, s.offset_y, s.spread]),
                    );
                    numbers.into_iter().any(|n| !n.is_finite())
                        || e.layer_blur < 0.
                        || e.background_blur < 0.
                        || e.shadows.iter().any(|s| s.blur < 0.)
                        || e.background_layer
                            .as_ref()
                            .is_some_and(|l| !is_valid_name(l))
                });
                if bad {
                    return Err(OpError::InvalidName("design effect".into()));
                }
                Ok(())
            }
            Op::SetFileAnnotation { .. } => Ok(()),
            Op::SetListElements { id, elements } => {
                let item = self.check_item(*id)?;
                let is_model = item.type_name == crate::list_model::LIST_MODEL;
                if !is_model && !crate::list_model::is_view(&item.type_name) {
                    return Err(OpError::UnknownProp {
                        type_name: item.type_name.clone(),
                        prop: "model".into(),
                    });
                }
                // A view's model is either the `model` property or an inline model.
                if !is_model && elements.is_some() && item.props.contains_key("model") {
                    return Err(OpError::InvalidName("model".into()));
                }
                for element in elements.iter().flatten() {
                    for (role, value) in element {
                        if !crate::list_model::valid_role(role) {
                            return Err(OpError::InvalidName(role.clone()));
                        }
                        if value.trim().is_empty() || crate::eval::parse_expr(value).is_none() {
                            return Err(OpError::InvalidName(value.clone()));
                        }
                    }
                }
                Ok(())
            }
            Op::SetDelegate { id, source } => {
                let item = self.check_item(*id)?;
                if !crate::list_model::is_view(&item.type_name) {
                    return Err(OpError::UnknownProp {
                        type_name: item.type_name.clone(),
                        prop: "delegate".into(),
                    });
                }
                if let Some(source) = source {
                    if crate::qml::syntax::parse(source).is_err() {
                        return Err(OpError::InvalidName("delegate".into()));
                    }
                }
                Ok(())
            }
            Op::SetViewPath { id, path } => {
                let item = self.check_item(*id)?;
                if item.type_name != "PathView" {
                    return Err(OpError::UnknownProp {
                        type_name: item.type_name.clone(),
                        prop: "path".into(),
                    });
                }
                let finite = path.as_ref().is_none_or(|p| {
                    p.handles()
                        .iter()
                        .all(|((x, y), _)| x.is_finite() && y.is_finite())
                });
                if !finite || path.as_ref().is_some_and(|p| p.segments.is_empty()) {
                    return Err(OpError::InvalidName("path".into()));
                }
                Ok(())
            }
            Op::SetGradient { id, gradient } => {
                let item = self.check_item(*id)?;
                // A Rectangle takes a plain Gradient; a shape takes a Qt Quick Shapes one.
                let shape = crate::studio_shapes::is_shape(&item.type_name);
                let kind_fits = gradient
                    .as_ref()
                    .is_none_or(|g| (g.kind == crate::eval::GradientKind::Plain) != shape);
                if !(item.type_name == "Rectangle" || shape) || !kind_fits {
                    return Err(OpError::UnknownProp {
                        type_name: item.type_name.clone(),
                        prop: "gradient".into(),
                    });
                }
                let bad = gradient.as_ref().is_some_and(|g| {
                    g.stops.is_empty()
                        || g.stops.iter().any(|stop| {
                            stop.position.source.trim().is_empty()
                                || stop.color.source.trim().is_empty()
                                || crate::eval::parse_expr(&stop.position.source).is_none()
                                || crate::eval::parse_expr(&stop.color.source).is_none()
                        })
                });
                if bad {
                    return Err(OpError::InvalidName("gradient".into()));
                }
                Ok(())
            }
            Op::SetFileBinding { id, name, value } => {
                let item = self.check_item(*id)?;
                let valid = !name.is_empty()
                    && name.split('.').all(|part| {
                        part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    });
                if !valid {
                    return Err(OpError::InvalidName(name.clone()));
                }
                // Known properties are set with `SetProp`.
                if self
                    .types
                    .get(&item.type_name)
                    .is_some_and(|info| info.prop(name).is_some())
                    || self.custom_property(*id, name).is_some()
                {
                    return Err(OpError::DuplicateName(name.clone()));
                }
                if value.as_ref().is_some_and(|v| v.trim().is_empty()) {
                    return Err(OpError::InvalidName(name.clone()));
                }
                Ok(())
            }
            Op::SetConnections { id, connections } => {
                self.check_item(*id)?;
                for c in connections {
                    if let crate::ConnectionTarget::Item(target) = c.target {
                        self.check_item(target)?;
                    }
                    if let Some(name) = &c.name {
                        let owned = self.item(*id).is_some_and(|item| {
                            item.connections
                                .iter()
                                .any(|o| o.name.as_ref() == Some(name))
                        });
                        if !owned && self.name_in_use(name) {
                            return Err(OpError::DuplicateName(name.clone()));
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Applies a validated op. Panics on ops that `validate` would reject.
    fn apply_unchecked(&mut self, op: Op) -> Op {
        match op {
            Op::InsertItem {
                subtree,
                parent,
                index,
            } => {
                let root_id = subtree.items[0].id;
                for mut item in subtree.items {
                    if item.id == root_id {
                        item.parent = Some(parent);
                    }
                    self.items.insert(item.id, item);
                }
                self.items
                    .get_mut(&parent)
                    .unwrap()
                    .children
                    .insert(index, root_id);
                for (state, id, prop, value) in subtree.overrides {
                    let ix = self.state_index(state).unwrap();
                    self.states[ix].overrides.insert((id, prop), value);
                }
                Op::RemoveItem { id: root_id }
            }
            Op::RemoveItem { id } => {
                let ids = self.subtree_ids(id);
                let removed: HashSet<ItemId> = ids.iter().copied().collect();
                let mut overrides = Vec::new();
                for state in &mut self.states {
                    state.overrides.retain(|(item, prop), value| {
                        if removed.contains(item) {
                            overrides.push((state.id, *item, prop.clone(), value.clone()));
                            false
                        } else {
                            true
                        }
                    });
                }
                let parent = self.items[&id].parent.unwrap();
                let index = self.index_in_parent(id).unwrap();
                self.items.get_mut(&parent).unwrap().children.remove(index);
                let items = ids
                    .iter()
                    .map(|id| self.items.remove(id).unwrap())
                    .collect();
                Op::InsertItem {
                    subtree: Subtree { items, overrides },
                    parent,
                    index,
                }
            }
            Op::MoveItem {
                id,
                new_parent,
                index,
            } => {
                let old_parent = self.items[&id].parent.unwrap();
                let old_index = self.index_in_parent(id).unwrap();
                self.items
                    .get_mut(&old_parent)
                    .unwrap()
                    .children
                    .remove(old_index);
                self.items
                    .get_mut(&new_parent)
                    .unwrap()
                    .children
                    .insert(index, id);
                self.items.get_mut(&id).unwrap().parent = Some(new_parent);
                Op::MoveItem {
                    id,
                    new_parent: old_parent,
                    index: old_index,
                }
            }
            Op::SetProp {
                id,
                state,
                prop,
                value,
            } => {
                let old = match state {
                    None => {
                        let props = &mut self.items.get_mut(&id).unwrap().props;
                        match value {
                            Some(value) => props.insert(prop.clone(), value),
                            None => props.remove(&prop),
                        }
                    }
                    Some(state) => {
                        let ix = self.state_index(state).unwrap();
                        let overrides = &mut self.states[ix].overrides;
                        let key = (id, prop.clone());
                        match value {
                            Some(value) => overrides.insert(key, value),
                            None => overrides.remove(&key),
                        }
                    }
                };
                Op::SetProp {
                    id,
                    state,
                    prop,
                    value: old,
                }
            }
            Op::RenameItem { id, name } => {
                let old = std::mem::replace(&mut self.items.get_mut(&id).unwrap().name, name);
                Op::RenameItem { id, name: old }
            }
            Op::AddState { state, index } => {
                let id = state.id;
                self.states.insert(index, state);
                Op::RemoveState { id }
            }
            Op::RemoveState { id } => {
                let index = self.state_index(id).unwrap();
                let state = self.states.remove(index);
                Op::AddState { state, index }
            }
            Op::EditState {
                id,
                name,
                when,
                extend,
            } => {
                let ix = self.state_index(id).unwrap();
                let state = &mut self.states[ix];
                Op::EditState {
                    id,
                    name: std::mem::replace(&mut state.name, name),
                    when: std::mem::replace(&mut state.when, when),
                    extend: std::mem::replace(&mut state.extend, extend),
                }
            }
            Op::MoveState { id, index } => {
                let old = self.state_index(id).unwrap();
                let state = self.states.remove(old);
                self.states.insert(index, state);
                Op::MoveState { id, index: old }
            }
            Op::SetDefaultState { state } => Op::SetDefaultState {
                state: std::mem::replace(&mut self.default_state, state),
            },
            Op::AddTransition { transition, index } => {
                let id = transition.id;
                self.transitions.insert(index, transition);
                Op::RemoveTransition { id }
            }
            Op::RemoveTransition { id } => {
                let index = self.transition_index(id).unwrap();
                let transition = self.transitions.remove(index);
                Op::AddTransition { transition, index }
            }
            Op::SetTransition { transition } => {
                let index = self.transition_index(transition.id).unwrap();
                Op::SetTransition {
                    transition: std::mem::replace(&mut self.transitions[index], transition),
                }
            }
            Op::AddTimeline { timeline, index } => {
                let id = timeline.id;
                self.timelines.insert(index, timeline);
                Op::RemoveTimeline { id }
            }
            Op::RemoveTimeline { id } => {
                let index = self.timeline_index(id).unwrap();
                let timeline = self.timelines.remove(index);
                Op::AddTimeline { timeline, index }
            }
            Op::SetTimeline { timeline } => {
                let index = self.timeline_index(timeline.id).unwrap();
                Op::SetTimeline {
                    timeline: std::mem::replace(&mut self.timelines[index], timeline),
                }
            }
            Op::AddImport { module } => {
                // Kept sorted, so undo restores the same list whatever the order.
                let index = self.imports.partition_point(|m| *m < module);
                self.imports.insert(index, module.clone());
                Op::RemoveImport { module }
            }
            Op::RemoveImport { module } => {
                self.imports.retain(|m| *m != module);
                Op::AddImport { module }
            }
            Op::SetHeader { header } => Op::SetHeader {
                header: std::mem::replace(
                    &mut std::sync::Arc::make_mut(&mut self.qml).header,
                    header,
                ),
            },
            Op::SetCustomProperties { id, properties } => Op::SetCustomProperties {
                id,
                properties: std::mem::replace(
                    &mut self.items.get_mut(&id).unwrap().custom,
                    properties,
                ),
            },
            Op::SetConnections { id, connections } => Op::SetConnections {
                id,
                connections: std::mem::replace(
                    &mut self.items.get_mut(&id).unwrap().connections,
                    connections,
                ),
            },
            Op::SetEditorFlags { id, flags } => Op::SetEditorFlags {
                id,
                flags: std::mem::replace(&mut self.items.get_mut(&id).unwrap().editor, flags),
            },
            Op::SetDesignEffect { id, effect } => Op::SetDesignEffect {
                id,
                effect: std::mem::replace(&mut self.items.get_mut(&id).unwrap().effect, effect),
            },
            Op::SetAnnotation { id, annotation } => Op::SetAnnotation {
                id,
                annotation: std::mem::replace(
                    &mut self.items.get_mut(&id).unwrap().annotation,
                    annotation.filter(|a| !a.is_empty()),
                ),
            },
            Op::SetFileAnnotation { annotation } => Op::SetFileAnnotation {
                annotation: std::mem::replace(&mut self.file_annotation, annotation),
            },
            Op::SetListElements { id, elements } => {
                let is_model = self
                    .items
                    .get(&id)
                    .is_some_and(|item| item.type_name == crate::list_model::LIST_MODEL);
                let layout = std::sync::Arc::make_mut(&mut self.qml)
                    .items
                    .entry(id)
                    .or_default();
                let slot = if is_model {
                    &mut layout.elements
                } else {
                    &mut layout.inline_model
                };
                Op::SetListElements {
                    id,
                    elements: std::mem::replace(slot, elements),
                }
            }
            Op::SetDelegate { id, source } => {
                let layout = std::sync::Arc::make_mut(&mut self.qml)
                    .items
                    .entry(id)
                    .or_default();
                Op::SetDelegate {
                    id,
                    source: std::mem::replace(
                        &mut layout.delegate,
                        source.map(|s| s.trim().to_string()),
                    ),
                }
            }
            Op::SetViewPath { id, path } => {
                let layout = std::sync::Arc::make_mut(&mut self.qml)
                    .items
                    .entry(id)
                    .or_default();
                Op::SetViewPath {
                    id,
                    path: std::mem::replace(&mut layout.view_path, path),
                }
            }
            Op::SetGradient { id, gradient } => {
                let layout = std::sync::Arc::make_mut(&mut self.qml)
                    .items
                    .entry(id)
                    .or_default();
                Op::SetGradient {
                    id,
                    gradient: std::mem::replace(&mut layout.gradient, gradient),
                }
            }
            Op::SetFileBinding { id, name, value } => {
                let extras = &mut std::sync::Arc::make_mut(&mut self.qml)
                    .items
                    .entry(id)
                    .or_default()
                    .extras;
                let old = match value {
                    Some(value) => extras.insert(name.clone(), Expr::new(value.trim())),
                    None => extras.remove(&name),
                };
                Op::SetFileBinding {
                    id,
                    name,
                    value: old.map(|expr| expr.source),
                }
            }
            Op::ReplaceDocument { document } => {
                let mut document = *document;
                document.revision = self.revision;
                document.types = self.types.clone();
                document.globals = self.globals.clone();
                document.models = self.models.clone();
                let old = std::mem::replace(self, document);
                Op::ReplaceDocument {
                    document: Box::new(old),
                }
            }
        }
    }
}

/// A dotted module name such as `QtQuick.Controls`.
fn is_valid_module(module: &str) -> bool {
    !module.is_empty()
        && module.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}
