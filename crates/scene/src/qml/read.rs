//! QML text to a [`SceneDocument`] and its [`QmlSource`] layout.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::syntax::{self, Member, MemberKind, Node, Object, Value};
use super::{parse_value, unquote, Entry, ItemLayout, LoadError, Loaded, QmlSource};
use crate::document::is_valid_name;
use crate::eval::{Gradient, GradientStop};
use crate::{
    Expr, Item, ItemId, Op, OpError, PropName, PropValue, SceneDocument, State, StateId, Subtree,
    TypeRegistry,
};

/// An item as read, before names and ids are settled.
struct Draft<'a> {
    type_name: &'a str,
    name: Option<String>,
    /// Known properties and their raw values, see [`dedent`].
    props: Vec<(PropName, String)>,
    entries: Vec<DraftEntry<'a>>,
    children: Vec<Draft<'a>>,
    /// The root's `states` member.
    states: Option<&'a Member<'a>>,
    /// Bindings on properties the model does not know, such as `anchors.fill`.
    extras: Vec<(PropName, String)>,
    gradient: Option<Gradient>,
    // Settled in `assign_names`.
    id: ItemId,
    implicit: bool,
}

/// Like [`Entry`], with property values still raw.
enum DraftEntry<'a> {
    Done(Entry),
    Prop {
        name: PropName,
        raw: String,
        trailing: &'a str,
    },
}

pub(super) fn read(text: &str, types: Arc<TypeRegistry>) -> Result<Loaded, LoadError> {
    let file = syntax::parse(text).map_err(|err| LoadError::Syntax {
        line: err.line,
        column: err.column,
        message: err.message,
    })?;
    if types.get(file.root.type_name).is_none() {
        return Err(LoadError::UnsupportedRoot(file.root.type_name.to_string()));
    }
    let mut root = draft(&file.root, &types, true);

    // Names: explicit ids first, then generated ones that avoid them.
    let mut taken = HashSet::new();
    collect_names(&root, &mut taken)?;
    let mut counters = HashMap::new();
    assign_names(&mut root, &mut taken, &mut counters);
    let mut ids = HashMap::new();
    collect_ids(&root, &mut ids);
    let id_of = |name: &str| ids.get(name).copied();

    // Build through ops, which validate names, types and value kinds. Parents come before
    // children, so each child is appended to its parent.
    let mut source = QmlSource {
        header: Some(file.header.to_string()),
        footer: Some(file.footer.to_string()),
        items: HashMap::new(),
    };
    let mut warnings = Vec::new();
    let root_name = root.name.clone().expect("assigned");
    if !is_valid_name(&root_name) {
        return Err(OpError::InvalidName(root_name).into());
    }
    let mut root_item = Item::new(root.type_name, root_name);
    root_item.id = root.id;
    let mut doc = SceneDocument::with_types(types.clone(), root_item);
    for (prop, value) in values(&root, &doc, &id_of) {
        doc.apply(Op::SetProp {
            id: root.id,
            state: None,
            prop,
            value: Some(value),
        })?;
    }
    let states_member = root.states;
    source.items.insert(root.id, layout(&root, &doc, &id_of));
    let children = std::mem::take(&mut root.children);
    for child in children {
        insert(child, root.id, &mut doc, &mut source, &id_of)?;
    }

    if let Some(member) = states_member {
        match read_states(member, &doc, &id_of) {
            Some(states) => {
                for (index, state) in states.into_iter().enumerate() {
                    doc.apply(Op::AddState { state, index })?;
                }
            }
            None => {
                // Keep the whole list as text in the `states` place.
                let layout = source.items.get_mut(&root.id).expect("inserted above");
                for entry in &mut layout.entries {
                    if matches!(entry, Entry::States) {
                        *entry = Entry::Text {
                            text: format!("{}{}", member.text, member.trailing),
                            column: member.column,
                        };
                    }
                }
                warnings.push(format!(
                    "Line {}: the states use features the editor cannot edit yet, so they are \
                     kept as text and not listed.",
                    line_of(text, member.text)
                ));
            }
        }
    }

    doc.qml = Arc::new(source);
    Ok(Loaded {
        document: doc,
        warnings,
    })
}

/// `raw` with up to `column` characters of indentation taken off its continuation lines,
/// so a multi-line value does not depend on how deeply its item was nested. Writing adds
/// the new depth back.
fn dedent(raw: &str, column: usize) -> String {
    let mut lines = raw.split('\n');
    let mut out = lines.next().unwrap_or_default().to_string();
    for line in lines {
        let trimmed = line.trim_start_matches([' ', '\t']);
        let removed = (line.len() - trimmed.len()).min(column);
        out.push('\n');
        out.push_str(&line[removed..]);
    }
    out
}

fn line_of(text: &str, part: &str) -> usize {
    let offset = part.as_ptr() as usize - text.as_ptr() as usize;
    text[..offset].matches('\n').count() + 1
}

fn insert(
    mut draft: Draft<'_>,
    parent: ItemId,
    doc: &mut SceneDocument,
    source: &mut QmlSource,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Result<(), LoadError> {
    let mut item = Item::new(draft.type_name, draft.name.clone().expect("assigned"));
    item.id = draft.id;
    // Value kinds come from the type, which the insert below validates.
    if let Some(info) = doc.types.get(draft.type_name) {
        for (prop, raw) in &draft.props {
            if let Some(spec) = info.prop(prop) {
                item.props
                    .insert(prop.clone(), parse_value(spec.kind, raw, id_of));
            }
        }
    }
    let index = doc.item(parent).map_or(0, |p| p.children.len());
    doc.apply(Op::InsertItem {
        subtree: Subtree::single(item),
        parent,
        index,
    })?;
    source.items.insert(draft.id, layout(&draft, doc, id_of));
    for child in std::mem::take(&mut draft.children) {
        insert(child, draft.id, doc, source, id_of)?;
    }
    Ok(())
}

fn values(
    draft: &Draft<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Vec<(PropName, PropValue)> {
    let info = doc
        .types
        .get(draft.type_name)
        .expect("checked when drafting");
    draft
        .props
        .iter()
        .filter_map(|(prop, raw)| {
            let spec = info.prop(prop)?;
            Some((prop.clone(), parse_value(spec.kind, raw, id_of)))
        })
        .collect()
}

fn layout(
    draft: &Draft<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> ItemLayout {
    let info = doc
        .types
        .get(draft.type_name)
        .expect("checked when drafting");
    let entries = draft
        .entries
        .iter()
        .map(|entry| match entry {
            DraftEntry::Done(entry) => entry.clone(),
            DraftEntry::Prop {
                name,
                raw,
                trailing,
            } => Entry::Prop {
                name: name.clone(),
                value: parse_value(info.prop(name).expect("known").kind, raw, id_of),
                raw: raw.clone(),
                trailing: trailing.to_string(),
            },
        })
        .collect();
    ItemLayout {
        entries,
        implicit_name: draft.implicit.then(|| draft.name.clone()).flatten(),
        extras: draft
            .extras
            .iter()
            .map(|(name, raw)| (name.clone(), Expr::new(raw.clone())))
            .collect(),
        gradient: draft.gradient.clone(),
    }
}

fn text_entry(member: &Member<'_>) -> DraftEntry<'static> {
    DraftEntry::Done(Entry::Text {
        text: format!("{}{}", member.text, member.trailing),
        column: member.column,
    })
}

/// A trailing comment on a member the editor rewrites, kept on its own line.
fn trailing_entry(member: &Member<'_>) -> Option<DraftEntry<'static>> {
    let comment = member.trailing.trim_start_matches([' ', '\t', ';', ',']);
    (!comment.is_empty()).then(|| {
        DraftEntry::Done(Entry::Text {
            text: comment.to_string(),
            column: member.column,
        })
    })
}

fn draft<'a>(object: &'a Object<'a>, types: &TypeRegistry, is_root: bool) -> Draft<'a> {
    let info = types.get(object.type_name).expect("callers check the type");
    let mut draft = Draft {
        type_name: object.type_name,
        name: None,
        props: Vec::new(),
        entries: Vec::new(),
        children: Vec::new(),
        states: None,
        extras: Vec::new(),
        gradient: None,
        id: ItemId::new(),
        implicit: false,
    };
    for node in &object.nodes {
        let member = match node {
            Node::Blank => {
                draft.entries.push(DraftEntry::Done(Entry::Blank));
                continue;
            }
            Node::Comment { text, column } => {
                draft.entries.push(DraftEntry::Done(Entry::Text {
                    text: text.to_string(),
                    column: *column,
                }));
                continue;
            }
            Node::Member(member) => member,
        };
        match &member.kind {
            MemberKind::Object(child) if types.get(child.type_name).is_some() => {
                draft.children.push(self::draft(child, types, false));
                draft.entries.push(DraftEntry::Done(Entry::Child));
                draft.entries.extend(trailing_entry(member));
            }
            MemberKind::Property {
                name: "id",
                value: Value::Expr(raw),
            } if draft.name.is_none() => {
                draft.name = Some(raw.trim().to_string());
                draft.entries.push(DraftEntry::Done(Entry::Id));
                draft.entries.extend(trailing_entry(member));
            }
            MemberKind::Property { name: "states", .. } if is_root && draft.states.is_none() => {
                draft.states = Some(member);
                draft.entries.push(DraftEntry::Done(Entry::States));
                draft.entries.extend(trailing_entry(member));
            }
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } if info.prop(name).is_some() => {
                let raw = dedent(raw, member.column);
                draft.props.push((name.to_string(), raw.clone()));
                draft.entries.push(DraftEntry::Prop {
                    name: name.to_string(),
                    raw,
                    trailing: member.trailing,
                });
            }
            MemberKind::Group { name, nodes } => match flatten_group(name, nodes) {
                Some(inner) => {
                    for (inner_name, inner_member, raw) in inner {
                        if info.prop(&inner_name).is_some() {
                            let raw = dedent(raw, inner_member.column);
                            draft.props.push((inner_name.clone(), raw.clone()));
                            draft.entries.push(DraftEntry::Prop {
                                name: inner_name,
                                raw,
                                trailing: inner_member.trailing,
                            });
                        } else {
                            draft
                                .extras
                                .push((inner_name.clone(), dedent(raw, inner_member.column)));
                            draft.entries.push(DraftEntry::Done(Entry::Text {
                                text: format!("{inner_name}: {raw}{}", inner_member.trailing),
                                column: inner_member.column,
                            }));
                        }
                    }
                    draft.entries.extend(trailing_entry(member));
                }
                None => draft.entries.push(text_entry(member)),
            },
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } => {
                draft
                    .extras
                    .push((name.to_string(), dedent(raw, member.column)));
                draft.entries.push(text_entry(member));
            }
            MemberKind::Property {
                name: "gradient",
                value: Value::Object(object),
            } => {
                draft.gradient = read_gradient(object);
                draft.entries.push(text_entry(member));
            }
            MemberKind::Other => {
                if let Some((name, raw)) = property_declaration(member.text) {
                    draft.extras.push((name, dedent(raw, member.column)));
                }
                draft.entries.push(text_entry(member));
            }
            _ => draft.entries.push(text_entry(member)),
        }
    }
    draft
}

/// The name and initial value of `property int count: 3` and the like, if it has one.
fn property_declaration(text: &str) -> Option<(PropName, &str)> {
    let mut rest = text.trim_start();
    loop {
        let word_end = rest.find(|c: char| c.is_whitespace())?;
        let word = &rest[..word_end];
        rest = rest[word_end..].trim_start();
        match word {
            "readonly" | "required" | "default" => continue,
            "property" => break,
            _ => return None,
        }
    }
    // The type, which may be generic such as `list<Item>`, then the name.
    let type_end = rest.find(|c: char| c.is_whitespace())?;
    rest = rest[type_end..].trim_start();
    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    let value = rest[name_end..].trim_start().strip_prefix(':')?;
    (!name.is_empty()).then(|| (name.to_string(), value.trim()))
}

/// `Gradient { orientation: Gradient.Horizontal; GradientStop { position: 0; color: "red" } }`.
fn read_gradient(object: &Object<'_>) -> Option<Gradient> {
    if object.type_name.rsplit('.').next() != Some("Gradient") {
        return None;
    }
    let mut gradient = Gradient {
        horizontal: false,
        stops: Vec::new(),
    };
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        match &member.kind {
            MemberKind::Property {
                name: "orientation",
                value: Value::Expr(raw),
            } => gradient.horizontal = raw.trim().ends_with("Horizontal"),
            MemberKind::Object(stop)
                if stop.type_name.rsplit('.').next() == Some("GradientStop") =>
            {
                let mut position = Expr::new("0");
                let mut color = Expr::new("\"black\"");
                for node in &stop.nodes {
                    if let Node::Member(Member {
                        kind:
                            MemberKind::Property {
                                name,
                                value: Value::Expr(raw),
                            },
                        ..
                    }) = node
                    {
                        match *name {
                            "position" => position = Expr::new(raw.trim()),
                            "color" => color = Expr::new(raw.trim()),
                            _ => {}
                        }
                    }
                }
                gradient.stops.push(GradientStop { position, color });
            }
            _ => {}
        }
    }
    (!gradient.stops.is_empty()).then_some(gradient)
}

/// `font { pixelSize: 12; bold: true }` as `font.pixelSize` and `font.bold`, when the group
/// holds only plain property values.
fn flatten_group<'a>(
    name: &str,
    nodes: &'a [Node<'a>],
) -> Option<Vec<(String, &'a Member<'a>, &'a str)>> {
    nodes
        .iter()
        .filter(|node| !matches!(node, Node::Blank))
        .map(|node| match node {
            Node::Member(
                member @ Member {
                    kind:
                        MemberKind::Property {
                            name: inner,
                            value: Value::Expr(raw),
                        },
                    ..
                },
            ) => Some((format!("{name}.{inner}"), member, *raw)),
            _ => None,
        })
        .collect()
}

fn collect_names(draft: &Draft<'_>, taken: &mut HashSet<String>) -> Result<(), LoadError> {
    if let Some(name) = &draft.name {
        if !taken.insert(name.clone()) {
            return Err(OpError::DuplicateName(name.clone()).into());
        }
    }
    draft
        .children
        .iter()
        .try_for_each(|child| collect_names(child, taken))
}

/// Gives every item without an id a generated one, such as `rectangle1`, and derives
/// every item's [`ItemId`] from its name.
fn assign_names(
    draft: &mut Draft<'_>,
    taken: &mut HashSet<String>,
    counters: &mut HashMap<String, usize>,
) {
    if draft.name.is_none() {
        let mut base = draft.type_name.to_string();
        if let Some(first) = base.get(..1) {
            base.replace_range(..1, &first.to_ascii_lowercase());
        }
        let counter = counters.entry(base.clone()).or_insert(0);
        let name = loop {
            *counter += 1;
            let candidate = format!("{base}{counter}");
            if !taken.contains(&candidate) {
                break candidate;
            }
        };
        taken.insert(name.clone());
        draft.name = Some(name);
        draft.implicit = true;
    }
    draft.id = ItemId::from_qml_id(draft.name.as_deref().expect("set above"));
    for child in &mut draft.children {
        assign_names(child, taken, counters);
    }
}

fn collect_ids(draft: &Draft<'_>, ids: &mut HashMap<String, ItemId>) {
    ids.insert(draft.name.clone().expect("assigned"), draft.id);
    for child in &draft.children {
        collect_ids(child, ids);
    }
}

/// The root's states, or `None` if they use anything the model cannot hold.
fn read_states(
    member: &Member<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Option<Vec<State>> {
    let MemberKind::Property { value, .. } = &member.kind else {
        return None;
    };
    let objects: Vec<&Object<'_>> = match value {
        Value::Object(object) => vec![object],
        Value::Array(nodes) => nodes
            .iter()
            .filter(|node| !matches!(node, Node::Blank))
            .map(|node| match node {
                Node::Member(Member {
                    kind: MemberKind::Object(object),
                    trailing: "",
                    ..
                }) => Some(object),
                _ => None,
            })
            .collect::<Option<_>>()?,
        Value::Expr(_) => return None,
    };
    let mut states = Vec::new();
    let mut names = HashSet::new();
    for object in objects {
        if object.type_name != "State" {
            return None;
        }
        let mut name = None;
        let mut when = None;
        let mut overrides = BTreeMap::new();
        for node in &object.nodes {
            let member = match node {
                Node::Blank => continue,
                Node::Member(member) if member.trailing.is_empty() => member,
                _ => return None,
            };
            match &member.kind {
                MemberKind::Property {
                    name: "name",
                    value: Value::Expr(raw),
                } if name.is_none() => name = Some(unquote(raw.trim())?),
                MemberKind::Property {
                    name: "when",
                    value: Value::Expr(raw),
                } if when.is_none() => when = Some(Expr::new(dedent(raw, member.column))),
                MemberKind::Object(changes) if changes.type_name == "PropertyChanges" => {
                    read_changes(changes, doc, id_of, &mut overrides)?;
                }
                _ => return None,
            }
        }
        let name = name.filter(|name| !name.trim().is_empty())?;
        if !names.insert(name.clone()) {
            return None;
        }
        states.push(State {
            id: StateId::from_qml_name(&name),
            name,
            when,
            overrides,
        });
    }
    Some(states)
}

/// Adds a `PropertyChanges` block's values to `overrides`. Reads both
/// `PropertyChanges { target: label; text: "Hi" }` and Qt 6's
/// `PropertyChanges { label.text: "Hi" }`.
fn read_changes(
    changes: &Object<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
    overrides: &mut BTreeMap<(ItemId, PropName), PropValue>,
) -> Option<()> {
    let mut target = None;
    let mut values = Vec::new();
    for node in &changes.nodes {
        match node {
            Node::Blank => {}
            Node::Member(Member {
                kind:
                    MemberKind::Property {
                        name,
                        value: Value::Expr(raw),
                    },
                trailing: "",
                column,
                ..
            }) => {
                if *name == "target" && target.is_none() {
                    target = Some(id_of(raw.trim())?);
                } else {
                    values.push((*name, dedent(raw, *column)));
                }
            }
            _ => return None,
        }
    }
    for (name, raw) in values {
        let (id, prop) = match target {
            Some(id) => (id, name),
            None => {
                let (item, prop) = name.split_once('.')?;
                (id_of(item)?, prop)
            }
        };
        let spec = doc.type_info(id)?.prop(prop)?;
        let value = parse_value(spec.kind, &raw, id_of);
        if overrides.insert((id, prop.to_string()), value).is_some() {
            return None;
        }
    }
    Some(())
}
