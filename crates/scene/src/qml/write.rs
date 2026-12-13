//! A [`SceneDocument`] to QML text, following each item's [`ItemLayout`] where it has one.

use std::collections::{HashMap, HashSet};

use super::connections::write_connection;
use super::timeline::{self as tl, TimelineWriter};
use super::{format_value, quote, Entry, ItemLayout};
use crate::{
    Animation, ConnectionId, ConnectionTarget, Easing, Item, ItemId, PropValue, SceneDocument,
    StateMatch, TimelineId, Transition,
};

pub(crate) const INDENT: &str = "    ";
pub(crate) const DEFAULT_HEADER: &str = "import QtQuick\nimport QtQuick.Controls\n\n";

pub(super) fn write(doc: &SceneDocument) -> String {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: None,
    };
    let header = doc.qml.header.as_deref().unwrap_or(DEFAULT_HEADER);
    let header = with_added_imports(header, doc.added_imports());
    if doc.timelines().is_empty() {
        writer.out.push_str(&header);
    } else {
        writer.out.push_str(&tl::with_import(&header));
    }
    writer.item(doc.root(), 0);
    let mut data = super::designer::DesignerData {
        file: doc.file_annotation.clone(),
        ..Default::default()
    };
    for (index, (id, _)) in doc.flatten().into_iter().enumerate() {
        let Some(item) = doc.item(id) else { continue };
        if item.editor != crate::EditorFlags::default() {
            data.flags.insert(index, item.editor);
        }
        if let Some(annotation) = item.annotation.as_ref().filter(|a| !a.is_empty()) {
            data.annotations.insert(index, annotation.clone());
        }
    }
    let footer = doc.qml.footer.as_deref().unwrap_or("\n");
    writer.out.push_str(&super::designer::write(footer, &data));
    writer.out
}

/// One item and its children as the text of a file of its own: the file's header and
/// imports, then the item. States, transitions and timelines stay behind: they belong to the
/// file's root.
pub(super) fn write_item(doc: &SceneDocument, id: ItemId) -> String {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: None,
    };
    let header = doc.qml.header.as_deref().unwrap_or(DEFAULT_HEADER);
    writer
        .out
        .push_str(&with_added_imports(header, doc.added_imports()));
    writer.item(id, 0);
    writer.out.push('\n');
    writer.out
}

/// Several items as one QML file: the header, then the items inside a plain `Item`
/// marked with [`super::SEVERAL_ITEMS`].
pub(super) fn write_items(doc: &SceneDocument, ids: &[ItemId]) -> String {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: None,
    };
    let header = doc.qml.header.as_deref().unwrap_or(DEFAULT_HEADER);
    writer
        .out
        .push_str(&with_added_imports(header, doc.added_imports()));
    writer.out.push_str("Item {\n    ");
    writer.out.push_str(super::SEVERAL_ITEMS);
    writer.out.push('\n');
    for id in ids {
        writer.out.push_str("    ");
        writer.item(*id, 1);
        writer.out.push('\n');
    }
    writer.out.push_str("}\n");
    writer.out
}

/// The header with `added` imports inserted after its last import line, or at its end if it
/// has none.
fn with_added_imports<'a>(header: &'a str, added: &[String]) -> std::borrow::Cow<'a, str> {
    if added.is_empty() {
        return header.into();
    }
    let lines: String = added.iter().map(|m| format!("import {m}\n")).collect();
    let mut offset = 0;
    let mut insert_at = None;
    for line in header.split_inclusive('\n') {
        offset += line.len();
        let trimmed = line.trim_start();
        if trimmed.starts_with("import ") || trimmed.starts_with("import\t") {
            insert_at = Some(offset);
        }
    }
    let mut out = header.to_string();
    match insert_at {
        Some(at) => {
            if !out[..at].ends_with('\n') {
                out.insert(at, '\n');
                out.insert_str(at + 1, &lines);
            } else {
                out.insert_str(at, &lines);
            }
        }
        None => {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&lines);
            out.push('\n');
        }
    }
    out.into()
}

/// Items something points at by name: state targets and item references. They need their
/// `id` written even if it was generated.
fn referenced_items(doc: &SceneDocument) -> HashSet<ItemId> {
    let mut referenced = HashSet::new();
    let add_value = |value: &PropValue, referenced: &mut HashSet<ItemId>| {
        if let PropValue::ItemRef(id) = value {
            referenced.insert(*id);
        }
    };
    for item in doc.items() {
        for value in item.props.values() {
            add_value(value, &mut referenced);
        }
    }
    for state in doc.states() {
        for ((id, _), value) in &state.overrides {
            referenced.insert(*id);
            add_value(value, &mut referenced);
        }
    }
    for transition in doc.transitions() {
        referenced.extend(transition.animations.iter().filter_map(|a| a.target));
    }
    for item in doc.items() {
        for connection in &item.connections {
            if let ConnectionTarget::Item(id) = connection.target {
                referenced.insert(id);
            }
        }
    }
    for timeline in doc.timelines() {
        referenced.extend(timeline.targets());
        if timeline
            .animations
            .iter()
            .any(|a| a.finished_state.is_some())
        {
            referenced.insert(doc.root());
        }
    }
    referenced
}

/// What to write for one member of an item, in order.
enum Out<'a> {
    Blank,
    RunStart,
    RunEnd(usize),
    Text(&'a str, usize),
    Id,
    Prop(&'a str, Option<&'a Entry>),
    Child(ItemId),
    States,
    DefaultState,
    Transitions,
    Timeline(TimelineId),
    Custom(&'a str, Option<&'a Entry>),
    Connection(ConnectionId),
    Extra(&'a str, Option<&'a Entry>),
    Effect(Option<&'a Entry>),
    Gradient(Option<&'a Entry>),
    ViewPath(Option<&'a Entry>),
    /// All of a ListModel's elements, written fresh.
    Elements,
    Delegate(Option<&'a Entry>),
    InlineModel(Option<&'a Entry>),
}

struct Writer<'d> {
    doc: &'d SceneDocument,
    out: String,
    referenced: HashSet<ItemId>,
    names: HashMap<ItemId, String>,
    /// One-line objects being settled by [`item_texts`], beside the document's.
    compact: HashMap<ItemId, (String, usize, String)>,
    /// When set, what is written for each run of members written together, by item and
    /// run: see [`run_texts`].
    captured: Option<HashMap<(ItemId, usize), String>>,
}

impl<'d> Writer<'d> {
    fn indent(&mut self, depth: usize) {
        for _ in 0..depth {
            self.out.push_str(INDENT);
        }
    }

    /// Writes possibly multi-line `text` at `depth`. Continuation lines lose up to
    /// `column` characters of their original indentation, so nested code keeps its shape.
    fn text_block(&mut self, depth: usize, text: &str, column: usize) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.out.push('\n');
                let trimmed = line.trim_start_matches([' ', '\t']);
                let removed = (line.len() - trimmed.len()).min(column);
                let line = &line[removed..];
                if line.is_empty() {
                    continue;
                }
                self.indent(depth);
                self.out.push_str(line);
            } else {
                self.indent(depth);
                self.out.push_str(line);
            }
        }
        self.out.push('\n');
    }

    /// Writes `Type { ... }` starting at the cursor and ending after the closing brace.
    /// An object read on one line stays on it while the editor would write it unchanged.
    fn item(&mut self, id: ItemId, depth: usize) {
        let start = self.out.len();
        self.item_expanded(id, depth);
        let compact = self.doc.qml.compact.get(&id).or_else(|| self.compact.get(&id));
        if let Some((raw, column, canonical)) = compact {
            if self.out[start..] == *canonical {
                let (raw, column) = (raw.clone(), *column);
                self.out.truncate(start);
                // As `text_block` does, without the first indent and the last newline.
                self.text_block(depth, &raw, column);
                self.out.pop();
                let first = start + depth * INDENT.len();
                self.out.replace_range(start..first, "");
            }
        }
    }

    fn item_expanded(&mut self, id: ItemId, depth: usize) {
        let doc = self.doc;
        let item = doc.item(id).expect("items in the tree exist");
        let layout = doc.qml.items.get(&id);
        let plan = self.plan(item, layout);
        self.out.push_str(&item.type_name);
        if plan
            .iter()
            .all(|out| matches!(out, Out::RunStart | Out::RunEnd(_)))
        {
            self.out.push_str(" {}");
            return;
        }
        self.out.push_str(" {\n");
        let inner = depth + 1;
        let mut runs: Vec<usize> = Vec::new();
        for out in plan {
            match out {
                Out::Blank => self.out.push('\n'),
                Out::RunStart => runs.push(self.out.len()),
                Out::RunEnd(run) => {
                    let start = runs.pop().unwrap_or(self.out.len());
                    self.end_run(id, run, start, inner);
                }
                Out::Text(text, column) => self.text_block(inner, text, column),
                Out::Id => {
                    self.indent(inner);
                    self.out.push_str("id: ");
                    self.out.push_str(&item.name);
                    self.out.push('\n');
                }
                Out::Prop(name, entry) => self.prop(item, name, entry, inner),
                Out::Child(child) => {
                    self.indent(inner);
                    self.item(child, inner);
                    self.out.push('\n');
                }
                Out::States => self.states(inner, Self::group_of(doc, id)),
                Out::DefaultState => self.default_state(inner),
                Out::Transitions => self.transitions(inner, Self::group_of(doc, id)),
                Out::Timeline(id) => self.timeline(id, inner),
                Out::Custom(name, entry) => self.custom(item, name, entry, inner),
                Out::Connection(id) => self.connection(item, id, inner),
                Out::Extra(name, entry) => self.extra(id, name, entry, inner),
                Out::Effect(entry) => self.effect(item, entry, inner),
                Out::Gradient(entry) => self.gradient(id, entry, inner),
                Out::ViewPath(entry) => self.view_path(id, entry, inner),
                Out::Elements => {
                    let elements = doc
                        .qml
                        .items
                        .get(&id)
                        .and_then(|l| l.elements.clone())
                        .unwrap_or_default();
                    for element in &elements {
                        self.text_block(inner, &crate::list_model::write_element(element), 0);
                    }
                }
                Out::Delegate(entry) => self.delegate(id, entry, inner),
                Out::InlineModel(entry) => self.inline_model(id, entry, inner),
            }
        }
        self.indent(depth);
        self.out.push('}');
    }

    /// Members written together end here: while what was just written for them from
    /// `start` is what the editor wrote for them when the file was read, their text is
    /// written instead.
    fn end_run(&mut self, id: ItemId, run: usize, start: usize, depth: usize) {
        let written = &self.out[start..];
        if let Some(captured) = &mut self.captured {
            captured.insert((id, run), written.to_string());
            return;
        }
        let doc = self.doc;
        let Some((raw, column, Some(canonical))) =
            doc.qml.items.get(&id).and_then(|l| l.runs.get(run))
        else {
            return;
        };
        if written == canonical {
            self.out.truncate(start);
            self.text_block(depth, raw, *column);
        }
    }

    fn custom(&mut self, item: &Item, name: &str, entry: Option<&Entry>, depth: usize) {
        let Some(property) = item.custom.iter().find(|p| p.name == name) else {
            return;
        };
        match entry {
            Some(Entry::Custom {
                read, text, column, ..
            }) if read == property => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => self.text_block(depth, &property.to_qml(), 0),
        }
    }

    fn connection(&mut self, item: &Item, id: ConnectionId, depth: usize) {
        let Some(connection) = item.connections.iter().find(|c| c.id == id) else {
            return;
        };
        let target = match &connection.target {
            ConnectionTarget::Item(target) => self.names.get(target).cloned().unwrap_or_default(),
            ConnectionTarget::Expr(text) => text.clone(),
        };
        match self.doc.qml.connections.get(&id) {
            Some((read, text, column))
                if read == connection
                    && match &read.target {
                        // A renamed target needs the new name written.
                        ConnectionTarget::Item(_) => text.contains(&format!("target: {target}")),
                        ConnectionTarget::Expr(_) => true,
                    } =>
            {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                self.indent(depth);
                let mut out = String::new();
                write_connection(connection, &target, depth, &mut out);
                self.out.push_str(&out);
                self.out.push('\n');
            }
        }
    }

    fn effect(&mut self, item: &Item, entry: Option<&Entry>, depth: usize) {
        let Some(effect) = &item.effect else { return };
        match entry {
            Some(Entry::Effect { read, text, column }) if read == effect => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                self.indent(depth);
                self.out
                    .push_str(&super::effects::write_effect(effect, depth));
                self.out.push('\n');
            }
        }
    }

    fn view_path(&mut self, id: ItemId, entry: Option<&Entry>, depth: usize) {
        let Some(path) = self.doc.view_path(id) else {
            return;
        };
        match entry {
            Some(Entry::ViewPath { read, text, column }) if read == path => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                let text = path.to_qml(depth);
                self.indent(depth);
                self.out.push_str(&text);
                self.out.push('\n');
            }
        }
    }

    fn gradient(&mut self, id: ItemId, entry: Option<&Entry>, depth: usize) {
        let Some(gradient) = self.doc.file_gradient(id) else {
            return;
        };
        match entry {
            Some(Entry::Gradient { read, text, column }) if read == gradient => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                let text = write_gradient(gradient, depth);
                self.indent(depth);
                self.out.push_str(&text);
                self.out.push('\n');
            }
        }
    }

    fn inline_model(&mut self, id: ItemId, entry: Option<&Entry>, depth: usize) {
        let Some(elements) = self
            .doc
            .qml
            .items
            .get(&id)
            .and_then(|l| l.inline_model.clone())
        else {
            return;
        };
        match entry {
            Some(Entry::InlineModel { read, text, column }) if *read == elements => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                let mut text = String::from("model: ListModel {\n");
                for element in &elements {
                    for line in crate::list_model::write_element(element).split('\n') {
                        text.push_str(INDENT);
                        text.push_str(line);
                        text.push('\n');
                    }
                }
                text.push('}');
                self.text_block(depth, &text, 0);
            }
        }
    }

    fn delegate(&mut self, id: ItemId, entry: Option<&Entry>, depth: usize) {
        let Some(source) = self.doc.delegate(id) else {
            return;
        };
        match entry {
            Some(Entry::Delegate { read, text, column }) if read == source => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                let text = format!("delegate: {source}");
                self.text_block(depth, &text, 0);
            }
        }
    }

    fn extra(&mut self, id: ItemId, name: &str, entry: Option<&Entry>, depth: usize) {
        let Some(expr) = self
            .doc
            .qml
            .items
            .get(&id)
            .and_then(|layout| layout.extras.get(name))
        else {
            return;
        };
        match entry {
            Some(Entry::Extra {
                read, text, column, ..
            }) if *read == expr.source => {
                let text = text.clone();
                self.text_block(depth, &text, *column);
            }
            _ => {
                let text = format!("{name}: {}", expr.source);
                self.text_block(depth, &text, 0);
            }
        }
    }

    fn value_text(&self, item: &Item, value: &PropValue) -> String {
        format_value(&item.type_name, value, |id| self.names.get(&id).cloned())
    }

    fn prop(&mut self, item: &Item, name: &str, entry: Option<&Entry>, depth: usize) {
        let value = &item.props[name];
        match entry {
            Some(Entry::Prop {
                value: read,
                raw,
                trailing,
                ..
            }) => {
                let text = if read == value {
                    format!("{name}: {raw}{trailing}")
                } else {
                    format!("{name}: {}{trailing}", self.value_text(item, value))
                };
                self.text_block(depth, &text, 0);
            }
            _ => {
                let text = format!("{name}: {}", self.value_text(item, value));
                self.text_block(depth, &text, 0);
            }
        }
    }

    /// The members to write: the layout's entries where their content still exists, with
    /// children placed in the model's order and new content added.
    fn plan<'a>(&self, item: &'a Item, layout: Option<&'a ItemLayout>) -> Vec<Out<'a>> {
        let is_root = item.id == self.doc.root();
        // The root and each StateGroup own states and transitions.
        let group = Self::group_of(self.doc, item.id);
        let owns_states = is_root || item.type_name == crate::document::STATE_GROUP;
        let has_states_in = self.doc.states_in(group).next().is_some();
        let has_transitions_in = self.doc.transitions_in(group).next().is_some();
        let needs_id = self.referenced.contains(&item.id)
            || layout.and_then(|l| l.implicit_name.as_ref()) != Some(&item.name);
        let mut children = item.children.iter().copied();
        let mut written = HashSet::new();
        let mut plan = Vec::new();
        let mut has_id = false;
        let mut has_states = false;
        let mut has_default = false;
        let mut has_transitions = false;
        let mut timelines_written = HashSet::new();
        let mut custom_written: HashSet<&str> = HashSet::new();
        let mut connections_written = HashSet::new();
        let mut extras_written: HashSet<&str> = HashSet::new();
        let mut has_effect = false;
        let mut has_gradient = false;
        let has_file_gradient = layout.is_some_and(|l| l.gradient.is_some());
        let has_view_path = layout.is_some_and(|l| l.view_path.is_some());
        let mut view_path_placed = false;
        let elements_changed =
            layout.is_some_and(|l| l.elements.as_ref().is_some_and(|e| *e != l.elements_read));
        let has_elements =
            layout.is_some_and(|l| l.elements.as_ref().is_some_and(|e| !e.is_empty()));
        let mut elements_placed = false;
        let has_delegate = layout.is_some_and(|l| l.delegate.is_some());
        let has_inline_model = layout.is_some_and(|l| l.inline_model.is_some());
        let mut inline_model_placed = false;
        let mut delegate_placed = false;
        let doc = self.doc;
        let write_default = is_root
            && (doc.default_state().is_some()
                || doc
                    .qml
                    .default_state
                    .as_ref()
                    .is_some_and(|read| read.state == doc.default_state()));
        for entry in layout.map_or(&[][..], |l| &l.entries) {
            match entry {
                Entry::Blank => plan.push(Out::Blank),
                Entry::RunStart => plan.push(Out::RunStart),
                Entry::RunEnd(run) => plan.push(Out::RunEnd(*run)),
                Entry::Text { text, column } => plan.push(Out::Text(text, *column)),
                Entry::Id => {
                    has_id = true;
                    if needs_id {
                        plan.push(Out::Id);
                    }
                }
                Entry::Prop { name, .. } => {
                    if item.props.contains_key(name) && written.insert(name.as_str()) {
                        plan.push(Out::Prop(name, Some(entry)));
                    }
                }
                Entry::Child => {
                    if let Some(child) = children.next() {
                        plan.push(Out::Child(child));
                    }
                }
                Entry::States => {
                    has_states = true;
                    if owns_states && has_states_in {
                        plan.push(Out::States);
                    }
                }
                Entry::DefaultState => {
                    has_default = true;
                    if write_default {
                        plan.push(Out::DefaultState);
                    }
                }
                Entry::Transitions => {
                    has_transitions = true;
                    if owns_states && has_transitions_in {
                        plan.push(Out::Transitions);
                    }
                }
                Entry::Timeline(id) => {
                    if is_root && doc.timeline(*id).is_some() && timelines_written.insert(*id) {
                        plan.push(Out::Timeline(*id));
                    }
                }
                Entry::Custom { name, .. } => {
                    if item.custom.iter().any(|p| &p.name == name)
                        && custom_written.insert(name.as_str())
                    {
                        plan.push(Out::Custom(name, Some(entry)));
                    }
                }
                Entry::Effect { .. } => {
                    has_effect = true;
                    if item.effect.is_some() {
                        plan.push(Out::Effect(Some(entry)));
                    }
                }
                Entry::Element { text, column } => {
                    if !elements_changed {
                        plan.push(Out::Text(text, *column));
                        elements_placed = true;
                    } else if !elements_placed {
                        plan.push(Out::Elements);
                        elements_placed = true;
                    }
                }
                Entry::InlineModel { .. } => {
                    if has_inline_model && !inline_model_placed {
                        plan.push(Out::InlineModel(Some(entry)));
                    }
                    inline_model_placed = true;
                }
                Entry::Delegate { .. } => {
                    if has_delegate && !delegate_placed {
                        plan.push(Out::Delegate(Some(entry)));
                    }
                    delegate_placed = true;
                }
                Entry::ViewPath { .. } => {
                    if has_view_path && !view_path_placed {
                        plan.push(Out::ViewPath(Some(entry)));
                    }
                    view_path_placed = true;
                }
                Entry::Gradient { .. } => {
                    if has_file_gradient && !has_gradient {
                        plan.push(Out::Gradient(Some(entry)));
                    }
                    has_gradient = true;
                }
                Entry::Extra { name, .. } => {
                    if layout.is_some_and(|l| l.extras.contains_key(name))
                        && extras_written.insert(name.as_str())
                    {
                        plan.push(Out::Extra(name, Some(entry)));
                    }
                }
                Entry::Connection(id) => {
                    if item.connections.iter().any(|c| c.id == *id)
                        && connections_written.insert(*id)
                    {
                        plan.push(Out::Connection(*id));
                    }
                }
            }
        }

        // Declarations added since loading go after the id and the other declarations.
        let new_custom: Vec<&str> = item
            .custom
            .iter()
            .map(|p| p.name.as_str())
            .filter(|name| !custom_written.contains(name))
            .collect();
        if !new_custom.is_empty() {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Custom(..)))
                .or_else(|| plan.iter().position(|out| matches!(out, Out::Id)))
                .map_or(0, |i| i + 1);
            plan.splice(
                at..at,
                new_custom.into_iter().map(|name| Out::Custom(name, None)),
            );
        }

        // Properties set since loading go after the last property, in the type's order.
        let mut new_props: Vec<&str> = item
            .props
            .keys()
            .map(String::as_str)
            .filter(|name| !written.contains(name))
            .collect();
        if !new_props.is_empty() {
            let info = self.doc.types().get(&item.type_name);
            let rank = |name: &str| {
                info.and_then(|info| info.props.iter().position(|spec| spec.name == name))
                    .unwrap_or(usize::MAX)
            };
            new_props.sort_by_key(|name| (rank(name), *name));
            let mut at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id))
                .map_or(0, |i| i + 1);
            // After the members written together that end there, which stay as they were.
            while matches!(plan.get(at), Some(Out::RunEnd(_))) {
                at += 1;
            }
            plan.splice(
                at..at,
                new_props.into_iter().map(|name| Out::Prop(name, None)),
            );
        }
        // Bindings kept as text added since loading go after the properties.
        let new_extras: Vec<&str> = layout
            .map(|l| {
                l.extras
                    .keys()
                    .map(String::as_str)
                    .filter(|name| !extras_written.contains(name))
                    .collect()
            })
            .unwrap_or_default();
        if !new_extras.is_empty() {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id | Out::Extra(..)))
                .map_or(0, |i| i + 1);
            plan.splice(
                at..at,
                new_extras.into_iter().map(|name| Out::Extra(name, None)),
            );
        }
        // An inline model added since loading goes after the properties.
        if has_inline_model && !inline_model_placed {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id | Out::Extra(..)))
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::InlineModel(None));
        }
        // A delegate added since loading goes after the properties and the model.
        if has_delegate && !delegate_placed {
            let at = plan
                .iter()
                .rposition(|out| {
                    matches!(
                        out,
                        Out::Prop(..) | Out::Id | Out::Extra(..) | Out::InlineModel(..)
                    )
                })
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::Delegate(None));
        }
        // Elements added to a model that had none go after the properties.
        if has_elements && !elements_placed {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id | Out::Extra(..)))
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::Elements);
        }
        // A path added since loading goes after the properties.
        if has_view_path && !view_path_placed {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id | Out::Extra(..)))
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::ViewPath(None));
        }
        // A gradient added since loading goes after the properties.
        if has_file_gradient && !has_gradient {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id | Out::Extra(..)))
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::Gradient(None));
        }
        // An effect added since loading goes after the properties, before the children.
        if item.effect.is_some() && !has_effect {
            let at = plan
                .iter()
                .rposition(|out| {
                    matches!(
                        out,
                        Out::Prop(..) | Out::Id | Out::Extra(..) | Out::Custom(..)
                    )
                })
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::Effect(None));
        }
        if write_default && !has_default {
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id))
                .map_or(0, |i| i + 1);
            plan.insert(at, Out::DefaultState);
        }
        if needs_id && !has_id {
            plan.insert(0, Out::Id);
        }
        plan.extend(children.map(Out::Child));
        plan.extend(
            item.connections
                .iter()
                .filter(|c| !connections_written.contains(&c.id))
                .map(|c| Out::Connection(c.id)),
        );
        if is_root {
            for timeline in doc.timelines() {
                if !timelines_written.contains(&timeline.id) {
                    plan.push(Out::Timeline(timeline.id));
                }
            }
        }
        if owns_states && !has_states && has_states_in {
            plan.push(Out::States);
        }
        if owns_states && !has_transitions && has_transitions_in {
            plan.push(Out::Transitions);
        }
        plan
    }

    fn default_state(&mut self, depth: usize) {
        let doc = self.doc;
        match &doc.qml.default_state {
            Some(read)
                if read.state == doc.default_state()
                    && read.state.is_none_or(|id| {
                        doc.state(id)
                            .is_some_and(|state| scene_state_id(&state.name) == id)
                    }) =>
            {
                let text = read.text.clone();
                self.text_block(depth, &text, read.column);
            }
            _ => {
                let name = doc
                    .default_state()
                    .and_then(|id| doc.state(id))
                    .map_or("", |state| state.name.as_str());
                self.text_block(depth, &format!("state: {}", quote(name)), 0);
            }
        }
    }

    fn state_names(&self, matched: &StateMatch) -> String {
        match matched {
            StateMatch::Any => "*".into(),
            StateMatch::States(states) => states
                .iter()
                .map(|state| {
                    state
                        .and_then(|id| self.doc.state(id))
                        .map_or("", |state| state.name.as_str())
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    /// The state group an item's states belong to: `None` for the root's own.
    fn group_of(doc: &SceneDocument, id: ItemId) -> Option<ItemId> {
        (id != doc.root()).then_some(id)
    }

    fn transitions(&mut self, depth: usize, group: Option<ItemId>) {
        let doc = self.doc;
        let transitions: Vec<&Transition> = doc.transitions_in(group).collect();
        if group.is_none() && doc.qml.single_transition && transitions.len() == 1 {
            let transition = transitions[0];
            self.indent(depth);
            self.out.push_str("transitions: ");
            match doc.qml.transitions.get(&transition.id) {
                Some((read, text, column)) if read == transition && self.names_unchanged(read) => {
                    let start = self.out.len();
                    self.text_block(0, text, *column);
                    self.out.pop();
                    // Continuation lines need the member's own depth.
                    let written = self.out.split_off(start);
                    let indent = INDENT.repeat(depth);
                    for (index, line) in written.split('\n').enumerate() {
                        if index > 0 {
                            self.out.push('\n');
                            if !line.is_empty() {
                                self.out.push_str(&indent);
                            }
                        }
                        self.out.push_str(line);
                    }
                }
                _ => {
                    let start = self.out.len();
                    self.transition(transition, depth);
                    let written = self.out.split_off(start);
                    self.out.push_str(written.trim_start_matches(' '));
                }
            }
            self.out.push('\n');
            return;
        }
        self.indent(depth);
        self.out.push_str("transitions: [\n");
        for (index, transition) in transitions.iter().enumerate() {
            let d = depth + 1;
            match doc.qml.transitions.get(&transition.id) {
                Some((read, text, column)) if read == *transition && self.names_unchanged(read) => {
                    self.text_block(d, text, *column);
                    // text_block ends with a newline; the separator goes before it.
                    self.out.pop();
                }
                _ => self.transition(transition, d),
            }
            if index + 1 < transitions.len() {
                self.out.push(',');
            }
            self.out.push('\n');
        }
        self.indent(depth);
        self.out.push_str("]\n");
    }

    /// Whether the states and items a read transition names are still called what they
    /// were, so its text still says the same thing.
    fn names_unchanged(&self, transition: &Transition) -> bool {
        let doc = self.doc;
        let states_ok = transition
            .from
            .named_states()
            .chain(transition.to.named_states())
            .all(|id| {
                doc.state(id).is_some_and(|state| {
                    let qml_name = match state.group.and_then(|g| doc.item(g)) {
                        Some(group) => format!("{}/{}", group.name, state.name),
                        None => state.name.clone(),
                    };
                    scene_state_id(&qml_name) == id
                })
            });
        let targets_ok = transition.animations.iter().all(|animation| {
            animation.target.is_none_or(|target| {
                doc.item(target)
                    .is_some_and(|item| ItemId::from_qml_id(&item.name) == target)
            })
        });
        states_ok && targets_ok
    }

    /// Writes `Transition { ... }` in Qt Design Studio's form: one parallel group holding
    /// a pause and an animation per bar. Ends after the closing brace.
    fn transition(&mut self, transition: &Transition, depth: usize) {
        let doc = self.doc;
        self.indent(depth);
        self.out.push_str("Transition {\n");
        let d = depth + 1;
        if let Some(name) = &transition.name {
            self.text_block(d, &format!("id: {name}"), 0);
        }
        let from = self.state_names(&transition.from);
        let to = self.state_names(&transition.to);
        self.text_block(d, &format!("from: {}", quote(&from)), 0);
        self.text_block(d, &format!("to: {}", quote(&to)), 0);
        if transition.reversible {
            self.text_block(d, "reversible: true", 0);
        }
        let animations: Vec<&Animation> = transition
            .animations
            .iter()
            .filter(|animation| animation.target.is_none_or(|t| doc.contains(t)))
            .collect();
        if !animations.is_empty() {
            self.text_block(d, "ParallelAnimation {", 0);
            for (index, animation) in animations.into_iter().enumerate() {
                if index > 0 {
                    self.out.push('\n');
                }
                let d = d + 1;
                self.text_block(d, "SequentialAnimation {", 0);
                self.text_block(d + 1, "PauseAnimation {", 0);
                self.text_block(d + 2, &format!("duration: {}", animation.delay), 0);
                self.text_block(d + 1, "}", 0);
                self.out.push('\n');
                self.text_block(d + 1, &format!("{} {{", animation.kind.qml_name()), 0);
                let e = d + 2;
                if let Some(target) = animation.target.and_then(|t| doc.item(t)) {
                    let name = target.name.clone();
                    self.text_block(e, &format!("target: {name}"), 0);
                }
                if !animation.property.is_empty() {
                    self.text_block(e, &format!("property: {}", quote(&animation.property)), 0);
                }
                self.text_block(e, &format!("duration: {}", animation.duration), 0);
                match &animation.easing {
                    Easing::Type(name) if name == "Linear" => {}
                    Easing::Type(name) => {
                        self.text_block(e, &format!("easing.type: Easing.{name}"), 0)
                    }
                    Easing::Bezier(points) => {
                        let points: Vec<String> =
                            points.iter().map(|p| super::format_number(*p)).collect();
                        self.text_block(
                            e,
                            &format!("easing.bezierCurve: [{}]", points.join(", ")),
                            0,
                        );
                    }
                }
                self.text_block(d + 1, "}", 0);
                self.text_block(d, "}", 0);
            }
            self.text_block(d, "}", 0);
        }
        self.indent(depth);
        self.out.push('}');
    }

    /// Writes a `Timeline { ... }` member: as it was read while unchanged, else generated.
    fn timeline(&mut self, id: TimelineId, depth: usize) {
        let doc = self.doc;
        let Some(timeline) = doc.timeline(id) else {
            return;
        };
        match doc.qml.timelines.get(&id) {
            Some((read, text, column)) if read == timeline && tl::names_unchanged(doc, read) => {
                self.text_block(depth, text, *column);
            }
            _ => {
                self.indent(depth);
                let writer = TimelineWriter {
                    doc,
                    names: &self.names,
                };
                writer.timeline(timeline, depth, &mut self.out);
                self.out.push('\n');
            }
        }
    }

    fn states(&mut self, depth: usize, group: Option<ItemId>) {
        let doc = self.doc;
        let order = Self::tree_order(doc);
        let states: Vec<&crate::State> = doc.states_in(group).collect();
        // `states: State { ... }`, unchanged, is written back without a list.
        if let ([state], None, true) = (states.as_slice(), group, doc.qml.single_state) {
            if let Some((raw, column, canonical)) = doc.qml.states.get(&state.id) {
                let start = self.out.len();
                self.state(state, depth + 1, &order);
                let same = self.out[start..] == *canonical;
                self.out.truncate(start);
                if same {
                    self.text_block(depth, &format!("states: {raw}"), *column);
                    return;
                }
            }
        }
        self.indent(depth);
        self.out.push_str("states: [\n");
        for (index, state) in states.iter().enumerate() {
            let d = depth + 1;
            let start = self.out.len();
            self.state(state, d, &order);
            if group.is_none() {
                if let Some((raw, column, canonical)) = doc.qml.states.get(&state.id) {
                    if self.out[start..] == *canonical {
                        self.out.truncate(start);
                        self.text_block(d, raw, *column);
                        // text_block ends with a newline; the separator goes before it.
                        self.out.pop();
                    }
                }
            }
            if index + 1 < states.len() {
                self.out.push(',');
            }
            self.out.push('\n');
        }
        self.indent(depth);
        self.out.push_str("]\n");
    }

    fn tree_order(doc: &SceneDocument) -> HashMap<ItemId, usize> {
        doc.flatten()
            .into_iter()
            .enumerate()
            .map(|(index, (id, _))| (id, index))
            .collect()
    }

    /// One `State { ... }` at `d`, from its indentation to its closing brace.
    fn state(&mut self, state: &crate::State, d: usize, order: &HashMap<ItemId, usize>) {
        let doc = self.doc;
        self.indent(d);
        self.out.push_str("State {\n");
        self.indent(d + 1);
        self.out.push_str("name: ");
        self.out.push_str(&super::quote(&state.name));
        self.out.push('\n');
        if let Some(extend) = state.extend.and_then(|id| doc.state(id)) {
            self.indent(d + 1);
            self.out.push_str("extend: ");
            self.out.push_str(&quote(&extend.name));
            self.out.push('\n');
        }
        if let Some(when) = &state.when {
            self.text_block(d + 1, &format!("when: {}", when.source), 0);
        }

        // One PropertyChanges per item, in tree order, properties in the type's order.
        let mut targets: Vec<ItemId> = Vec::new();
        for (id, _) in state.overrides.keys() {
            if targets.last() != Some(id) && doc.contains(*id) {
                targets.push(*id);
            }
        }
        targets.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
        targets.dedup();
        for id in targets {
            let item = doc.item(id).expect("checked above");
            let info = doc.types().get(&item.type_name);
            let mut props: Vec<(&str, &PropValue)> = state
                .overrides
                .range((id, String::new())..)
                .take_while(|((item_id, _), _)| *item_id == id)
                .map(|((_, prop), value)| (prop.as_str(), value))
                .collect();
            props.sort_by_key(|(name, _)| {
                info.and_then(|info| info.props.iter().position(|spec| spec.name == *name))
                    .unwrap_or(usize::MAX)
            });
            self.indent(d + 1);
            self.out.push_str("PropertyChanges {\n");
            self.indent(d + 2);
            self.out.push_str("target: ");
            self.out.push_str(&item.name);
            self.out.push('\n');
            for (prop, value) in props {
                let text = format!("{prop}: {}", self.value_text(item, value));
                self.text_block(d + 2, &text, 0);
            }
            self.indent(d + 1);
            self.out.push_str("}\n");
        }
        let writer = TimelineWriter {
            doc,
            names: &self.names,
        };
        writer.state_changes(state.id, d + 1, &mut self.out);
        self.indent(d);
        self.out.push('}');
    }
}

/// The text the editor writes for the root's state `id`, at `depth`: what a state read
/// from the file is compared with to tell whether it can be written back as it was.
/// What the editor writes for each run of members written together, by item and run.
pub(super) fn run_texts(doc: &SceneDocument) -> HashMap<(ItemId, usize), String> {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: Some(HashMap::new()),
    };
    writer.item(doc.root(), 0);
    writer.captured.unwrap_or_default()
}

/// What the editor writes for each `(item, text, depth)` read on one line, as
/// [`Writer::item`] would expand it, by item. Inner ones first, so an outer one is
/// compared with its inner ones kept on their lines.
pub(super) fn item_texts(
    doc: &SceneDocument,
    items: Vec<(ItemId, String, usize, usize)>,
) -> HashMap<ItemId, (String, usize, String)> {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: None,
    };
    let mut items = items;
    items.sort_by_key(|(_, _, _, depth)| std::cmp::Reverse(*depth));
    for (id, raw, column, depth) in items {
        if doc.item(id).is_none() {
            continue;
        }
        writer.out.clear();
        writer.item_expanded(id, depth);
        let canonical = std::mem::take(&mut writer.out);
        writer.compact.insert(id, (raw, column, canonical));
    }
    writer.compact
}

pub(super) fn state_text(doc: &SceneDocument, id: crate::StateId, depth: usize) -> Option<String> {
    let state = doc.state(id)?;
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: HashSet::new(),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
        compact: HashMap::new(),
        captured: None,
    };
    let order = Writer::tree_order(doc);
    writer.state(state, depth, &order);
    Some(writer.out)
}

fn scene_state_id(name: &str) -> crate::StateId {
    crate::StateId::from_qml_name(name)
}

/// `Gradient { ... }` with one `GradientStop` per line, ending at the closing brace.
fn write_gradient(gradient: &crate::eval::Gradient, depth: usize) -> String {
    let pad = |depth: usize| INDENT.repeat(depth);
    let mut out = format!("gradient: {} {{\n", gradient.kind.type_name());
    for (name, value) in gradient.kind.props() {
        out.push_str(&format!("{}{name}: {}\n", pad(depth + 1), value.source));
    }
    if gradient.horizontal && gradient.kind == crate::eval::GradientKind::Plain {
        out.push_str(&format!(
            "{}orientation: Gradient.Horizontal\n",
            pad(depth + 1)
        ));
    }
    for stop in &gradient.stops {
        out.push_str(&format!(
            "{}GradientStop {{ position: {}; color: {} }}\n",
            pad(depth + 1),
            stop.position.source,
            stop.color.source
        ));
    }
    out.push_str(&pad(depth));
    out.push('}');
    out
}
