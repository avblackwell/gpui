//! A [`SceneDocument`] to QML text, following each item's [`ItemLayout`] where it has one.

use std::collections::{HashMap, HashSet};

use super::{format_value, Entry, ItemLayout};
use crate::{Item, ItemId, PropValue, SceneDocument};

const INDENT: &str = "    ";
const DEFAULT_HEADER: &str = "import QtQuick\nimport QtQuick.Controls\n\n";

pub(super) fn write(doc: &SceneDocument) -> String {
    let mut writer = Writer {
        doc,
        out: String::new(),
        referenced: referenced_items(doc),
        names: doc
            .items()
            .map(|item| (item.id, item.name.clone()))
            .collect(),
    };
    writer
        .out
        .push_str(doc.qml.header.as_deref().unwrap_or(DEFAULT_HEADER));
    writer.item(doc.root(), 0);
    writer
        .out
        .push_str(doc.qml.footer.as_deref().unwrap_or("\n"));
    writer.out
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
    referenced
}

/// What to write for one member of an item, in order.
enum Out<'a> {
    Blank,
    Text(&'a str, usize),
    Id,
    Prop(&'a str, Option<&'a Entry>),
    Child(ItemId),
    States,
}

struct Writer<'d> {
    doc: &'d SceneDocument,
    out: String,
    referenced: HashSet<ItemId>,
    names: HashMap<ItemId, String>,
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
    fn item(&mut self, id: ItemId, depth: usize) {
        let doc = self.doc;
        let item = doc.item(id).expect("items in the tree exist");
        let layout = doc.qml.items.get(&id);
        let plan = self.plan(item, layout);
        self.out.push_str(&item.type_name);
        if plan.is_empty() {
            self.out.push_str(" {}");
            return;
        }
        self.out.push_str(" {\n");
        let inner = depth + 1;
        for out in plan {
            match out {
                Out::Blank => self.out.push('\n'),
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
                Out::States => self.states(inner),
            }
        }
        self.indent(depth);
        self.out.push('}');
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
        let needs_id = self.referenced.contains(&item.id)
            || layout.and_then(|l| l.implicit_name.as_ref()) != Some(&item.name);
        let mut children = item.children.iter().copied();
        let mut written = HashSet::new();
        let mut plan = Vec::new();
        let mut has_id = false;
        let mut has_states = false;
        for entry in layout.map_or(&[][..], |l| &l.entries) {
            match entry {
                Entry::Blank => plan.push(Out::Blank),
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
                    if is_root && !self.doc.states().is_empty() {
                        plan.push(Out::States);
                    }
                }
            }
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
            let at = plan
                .iter()
                .rposition(|out| matches!(out, Out::Prop(..) | Out::Id))
                .map_or(0, |i| i + 1);
            plan.splice(
                at..at,
                new_props.into_iter().map(|name| Out::Prop(name, None)),
            );
        }
        if needs_id && !has_id {
            plan.insert(0, Out::Id);
        }
        plan.extend(children.map(Out::Child));
        if is_root && !has_states && !self.doc.states().is_empty() {
            plan.push(Out::States);
        }
        plan
    }

    fn states(&mut self, depth: usize) {
        let doc = self.doc;
        let order: HashMap<ItemId, usize> = doc
            .flatten()
            .into_iter()
            .enumerate()
            .map(|(index, (id, _))| (id, index))
            .collect();
        self.indent(depth);
        self.out.push_str("states: [\n");
        let states = doc.states();
        for (index, state) in states.iter().enumerate() {
            let d = depth + 1;
            self.indent(d);
            self.out.push_str("State {\n");
            self.indent(d + 1);
            self.out.push_str("name: ");
            self.out.push_str(&super::quote(&state.name));
            self.out.push('\n');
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
            self.indent(d);
            self.out.push('}');
            if index + 1 < states.len() {
                self.out.push(',');
            }
            self.out.push('\n');
        }
        self.indent(depth);
        self.out.push_str("]\n");
    }
}
