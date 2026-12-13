//! QML text to a [`SceneDocument`] and its [`QmlSource`] layout.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::connections as cn;
use super::syntax::{self, Member, MemberKind, Node, Object, Value};
use super::timeline::{self as tl, StateChanges};
use super::{
    parse_value, unquote, DefaultStateSource, Entry, ItemLayout, LoadError, Loaded, QmlSource,
};
use crate::document::is_valid_name;
use crate::eval::{Gradient, GradientKind, GradientStop};
use crate::{
    Animation, AnimationKind, Connection, ConnectionId, ConnectionTarget, CustomProperty,
    DesignEffect, Easing, Expr, Item, ItemId, Op, OpError, PropName, PropValue, SceneDocument,
    State, StateId, StateMatch, Subtree, Timeline, TimelineId, Transition, TransitionId,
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
    /// The root's `states`, `state` and `transitions` members.
    states: Option<&'a Member<'a>>,
    /// Bindings on properties the model does not know, such as `anchors.fill`.
    extras: Vec<(PropName, String)>,
    gradient: Option<Gradient>,
    view_path: Option<crate::view_path::ViewPath>,
    elements: Vec<crate::list_model::ListElement>,
    delegate: Option<String>,
    /// An ApplicationWindow's or Page's `header`, `footer` and `menuBar` objects.
    slots: Vec<(String, String)>,
    inline_model: Option<Vec<crate::list_model::ListElement>>,
    default_state: Option<&'a Member<'a>>,
    transitions: Option<&'a Member<'a>>,
    /// The root's `Timeline` objects, with the id each will have.
    timelines: Vec<(&'a Object<'a>, &'a Member<'a>, TimelineId)>,
    /// `property` declarations.
    custom: Vec<CustomProperty>,
    /// The `DesignEffect` object, if the model covers it.
    effect: Option<DesignEffect>,
    /// `Connections` objects with their text and column, targets not yet resolved.
    connections: Vec<(Connection, String, usize)>,
    /// The object's whole text and column, when it is not in the editor's style: on one
    /// line (`Label { text: "Hi" }`), or with members on its first or last line.
    compact: Option<Kept>,
    /// Members written together, as `x: 1; y: 2` or `font { bold: true }`: their text and
    /// column. Their entries are between [`Entry::RunStart`] and [`Entry::RunEnd`].
    runs: Vec<Kept>,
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
    read_reserving(text, types, &|_| false)
}

/// The types `header`'s qualified imports name: with `import QtQuick.Controls as C`,
/// `C.Button` is a `Button`. `import QtQuick.Templates as T`, which Qt Design Studio's
/// custom controls use, names the controls' unstyled templates: `T.Button` has a
/// button's properties, and the canvas draws only what the file puts in it.
pub(crate) fn with_qualified_types(types: Arc<TypeRegistry>, header: &str) -> Arc<TypeRegistry> {
    let mut aliases = Vec::new();
    for line in header.lines() {
        let words: Vec<&str> = line
            .trim()
            .trim_end_matches(';')
            .split_whitespace()
            .collect();
        if let ["import", module, .., "as", qualifier] = words.as_slice() {
            if !module.starts_with('"') && qualifier.starts_with(|c: char| c.is_ascii_uppercase()) {
                aliases.push((*module, *qualifier));
            }
        }
    }
    if aliases.is_empty() {
        return types;
    }
    let mut out = (*types).clone();
    for (module, qualifier) in aliases {
        let provider = match module {
            "QtQuick.Templates" => "QtQuick.Controls",
            // A style's module, such as `QtQuick.Controls.Fusion`, has the same controls.
            style if style.starts_with("QtQuick.Controls.") => "QtQuick.Controls",
            other => other,
        };
        for info in types.iter().filter(|info| info.module == provider) {
            let mut alias = info.clone();
            alias.name = crate::components::intern(&format!("{qualifier}.{}", info.name));
            alias.module = crate::components::intern(module);
            out.register(alias);
        }
    }
    Arc::new(out)
}

/// The file's inline components (`component Badge: Rectangle { ... }` in the root) as
/// types of the file, with the text of each, by name. One that uses another reads once
/// that one is known.
fn member_name<'a>(member: &Member<'a>) -> &'a str {
    match &member.kind {
        MemberKind::Property { name, .. } | MemberKind::Group { name, .. } => name,
        _ => "",
    }
}

fn with_inline_components(
    types: Arc<TypeRegistry>,
    file: &syntax::File<'_>,
) -> (Arc<TypeRegistry>, Vec<(String, String)>) {
    let mut pending: Vec<(String, String)> = file
        .root
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Member(Member {
                kind: MemberKind::Other,
                text,
                column,
                ..
            }) => {
                let rest = text.trim_start().strip_prefix("component")?;
                let (name, body) = rest.split_once(':')?;
                let name = name.trim();
                crate::components::is_component_name(name)
                    .then(|| (name.to_string(), dedent(body.trim(), *column)))
            }
            _ => None,
        })
        .collect();
    if pending.is_empty() {
        return (types, Vec::new());
    }
    let mut out = (*types).clone();
    let mut read = Vec::new();
    loop {
        let before = pending.len();
        let shared = Arc::new(out.clone());
        pending.retain(|(name, body)| {
            let text = format!("{}{body}\n", file.header);
            match super::read::read(&text, shared.clone()) {
                Ok(loaded) if crate::components::is_popup_root(&loaded.document) => {
                    out.mark_non_visual(name);
                    false
                }
                Ok(loaded) => {
                    out.register(crate::components::component_type(name, &loaded.document));
                    read.push((name.clone(), body.clone()));
                    false
                }
                // `component Theme: QtObject { ... }` draws nothing where it is used.
                Err(LoadError::UnsupportedRoot(root))
                    if crate::diagnostics::is_non_visual(&root) || shared.is_non_visual(&root) =>
                {
                    out.mark_non_visual(name);
                    false
                }
                Err(_) => true,
            }
        });
        if pending.is_empty() || pending.len() == before {
            return (Arc::new(out), read);
        }
    }
}

/// Reads like [`read`], but generated names also avoid every name `reserved` accepts.
pub(super) fn read_reserving(
    text: &str,
    types: Arc<TypeRegistry>,
    reserved: &dyn Fn(&str) -> bool,
) -> Result<Loaded, LoadError> {
    let file = syntax::parse(text).map_err(|err| LoadError::Syntax {
        line: err.line,
        column: err.column,
        message: err.message,
    })?;
    let types = with_qualified_types(types, file.header);
    let (types, inline_components) = with_inline_components(types, &file);
    if types.get(file.root.type_name).is_none() {
        return Err(LoadError::UnsupportedRoot(file.root.type_name.to_string()));
    }
    let mut root = draft(&file.root, &types, true, text);

    // Names: explicit ids first, then generated ones that avoid them.
    let mut taken = HashSet::new();
    collect_names(&root, &mut taken)?;
    let mut counters = HashMap::new();
    assign_names(&mut root, &mut taken, &mut counters, reserved);
    let mut ids = HashMap::new();
    collect_ids(&root, &mut ids);
    let mut offsets = HashMap::new();
    collect_offsets(&root, text, &mut offsets);
    let mut compact = Vec::new();
    collect_compact(&root, &mut compact);
    let root_text = &text[file.header.len()..text.len() - file.footer.len()];
    if !in_editor_style(root_text, file.root.type_name, text) {
        compact.push((root.id, Kept::new(root_text, 0, text)));
    }
    let id_of = |name: &str| ids.get(name).copied();

    // Build through ops, which validate names, types and value kinds. Parents come before
    // children, so each child is appended to its parent.
    let mut source = QmlSource {
        header: Some(file.header.to_string()),
        footer: Some(file.footer.to_string()),
        items: HashMap::new(),
        inline_components,
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let root_name = root.name.clone().expect("assigned");
    if !is_valid_name(&root_name) {
        return Err(OpError::InvalidName(root_name).into());
    }
    let mut root_item = Item::new(root.type_name, root_name);
    root_item.id = root.id;
    root_item.custom = root.custom.clone();
    root_item.effect = root.effect.clone();
    let mut pending = vec![(root.id, std::mem::take(&mut root.connections))];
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
    let mut groups = Vec::new();
    for child in children {
        insert(
            child,
            root.id,
            &mut doc,
            &mut source,
            &id_of,
            &mut pending,
            &mut groups,
        )?;
    }
    // Connections last, once every item they may target exists.
    for (owner, connections) in pending {
        if connections.is_empty() {
            continue;
        }
        let mut resolved = Vec::new();
        for (mut connection, text, column) in connections {
            if let ConnectionTarget::Expr(name) = &connection.target {
                if let Some(id) = id_of(name) {
                    connection.target = ConnectionTarget::Item(id);
                }
            }
            source
                .connections
                .insert(connection.id, (connection.clone(), text, column));
            resolved.push(connection);
        }
        doc.apply(Op::SetConnections {
            id: owner,
            connections: resolved,
        })?;
    }

    // Names of timelines (`true`) and their animations (`false`), for state changes.
    let mut timeline_names: HashMap<String, bool> = HashMap::new();
    for (object, _, _) in &root.timelines {
        let (name, animations) = tl::declared_names(object);
        timeline_names.extend(name.map(|n| (n.to_string(), true)));
        timeline_names.extend(animations.into_iter().map(|n| (n.to_string(), false)));
    }
    let mut state_changes: Vec<(StateId, StateChanges)> = Vec::new();
    let mut states_ok = true;
    let mut state_texts: Vec<(&str, usize)> = Vec::new();
    if let Some(member) = states_member {
        state_texts = read_state_texts(member);
        match read_states(member, &doc, &id_of, &timeline_names, &mut state_changes) {
            Some(states) => {
                // Add them all, then link `extend`, so a state may extend a later one.
                let mut extends = Vec::new();
                for (index, (mut state, extend)) in states.into_iter().enumerate() {
                    state.extend = None;
                    extends.push((state.id, extend));
                    doc.apply(Op::AddState { state, index })?;
                }
                let mut linked = true;
                for (id, extend) in extends {
                    let Some(extend) = extend else { continue };
                    let state = doc.state(id).expect("added above").clone();
                    let edit = doc.find_state(&extend).map(|base| Op::EditState {
                        id,
                        name: state.name,
                        when: state.when,
                        extend: Some(base.id),
                    });
                    if !edit.is_some_and(|edit| doc.apply(edit).is_ok()) {
                        linked = false;
                    }
                }
                if !linked {
                    doc.states.clear();
                    states_ok = false;
                }
            }
            None => states_ok = false,
        }
        if !states_ok {
            preserve(&mut source, root.id, Entry::States, member);
            warnings.push(format!(
                "Line {}: the states use features the editor cannot edit yet, so they are \
                 kept as text and not listed.",
                line_of(text, member.text)
            ));
        }
    }

    // Timelines, and what the states do with them.
    let read_timelines = |doc: &SceneDocument, states_ok: bool| -> Vec<Option<Timeline>> {
        let state_of = |name: &str| {
            states_ok
                .then(|| doc.find_state(name).map(|state| state.id))
                .flatten()
        };
        root.timelines
            .iter()
            .enumerate()
            .map(|(index, (object, _, _))| tl::read_timeline(object, index, doc, &state_of, &id_of))
            .collect()
    };
    let mut timelines = read_timelines(&doc, states_ok);
    if states_ok && !state_changes.is_empty() {
        let mut read: Vec<Timeline> = timelines.iter().flatten().cloned().collect();
        match tl::apply_state_changes(&mut read, &state_changes) {
            Some(()) => {
                let mut read = read.into_iter();
                for slot in timelines.iter_mut().filter(|slot| slot.is_some()) {
                    *slot = read.next();
                }
            }
            None => {
                // The states bind timelines in a way the model cannot hold: keep both as
                // text.
                doc.states.clear();
                states_ok = false;
                if let Some(member) = states_member {
                    preserve(&mut source, root.id, Entry::States, member);
                    warnings.push(format!(
                        "Line {}: the states use features the editor cannot edit yet, so \
                         they are kept as text and not listed.",
                        line_of(text, member.text)
                    ));
                }
                timelines = read_timelines(&doc, false);
            }
        }
    }
    let mut timeline_index = 0;
    for ((_, member, id), timeline) in root.timelines.iter().zip(timelines) {
        match timeline {
            Some(timeline) => {
                source.timelines.insert(
                    timeline.id,
                    (timeline.clone(), member.text.to_string(), member.column),
                );
                doc.apply(Op::AddTimeline {
                    timeline,
                    index: timeline_index,
                })?;
                timeline_index += 1;
            }
            None => {
                let layout = source.items.get_mut(&root.id).expect("root layout exists");
                for slot in &mut layout.entries {
                    if matches!(slot, Entry::Timeline(slot_id) if slot_id == id) {
                        *slot = Entry::Text {
                            text: format!("{}{}", member.text, member.trailing),
                            column: member.column,
                        };
                    }
                }
                warnings.push(format!(
                    "Line {}: the timeline uses features the editor cannot edit yet, so it is \
                     kept as text and not listed.",
                    line_of(text, member.text)
                ));
            }
        }
    }

    if let Some(member) = root.default_state {
        let read = match &member.kind {
            MemberKind::Property {
                value: Value::Expr(raw),
                ..
            } => unquote(raw.trim()),
            _ => None,
        };
        let state = match read.as_deref() {
            Some("") => Some(None),
            Some(name) if states_ok => doc.find_state(name).map(|state| Some(state.id)),
            _ => None,
        };
        match state {
            Some(state) => {
                doc.default_state = state;
                source.default_state = Some(DefaultStateSource {
                    state,
                    text: format!("{}{}", member.text, member.trailing),
                    column: member.column,
                });
            }
            None => {
                preserve(&mut source, root.id, Entry::DefaultState, member);
                source.default_state_preserved = true;
            }
        }
    }

    if let Some(member) = root.transitions {
        let state_of = |name: &str| doc.find_state(name).map(|state| state.id);
        match read_transitions(member, &doc, states_ok, &state_of, &id_of) {
            Some(transitions) => {
                source.single_transition = matches!(
                    member.kind,
                    MemberKind::Property {
                        value: Value::Object(_),
                        ..
                    }
                );
                for (index, (transition, raw, column)) in transitions.into_iter().enumerate() {
                    source
                        .transitions
                        .insert(transition.id, (transition.clone(), raw, column));
                    doc.apply(Op::AddTransition { transition, index })?;
                }
            }
            None => {
                preserve(&mut source, root.id, Entry::Transitions, member);
                warnings.push(format!(
                    "Line {}: the transitions use features the editor cannot edit yet, so \
                     they are kept as text and not listed.",
                    line_of(text, member.text)
                ));
            }
        }
    }

    for (group, states_member, transitions_member) in groups {
        read_group(
            group,
            states_member,
            transitions_member,
            text,
            &mut doc,
            &mut source,
            &id_of,
            &timeline_names,
            &mut warnings,
        )?;
    }

    doc.qml = Arc::new(source);
    // Editor flags from the Designer block, by depth-first item index.
    let designer = super::designer::read(file.footer);
    for (index, (id, _)) in doc.flatten().into_iter().enumerate() {
        if let Some(flags) = designer.flags.get(&index) {
            doc.apply(Op::SetEditorFlags { id, flags: *flags })?;
        }
        if let Some(annotation) = designer.annotations.get(&index) {
            doc.apply(Op::SetAnnotation {
                id,
                annotation: Some(annotation.clone()),
            })?;
        }
    }
    doc.file_annotation = designer.file;
    // The root's states as read, to write back unchanged ones as they were.
    let root_states: Vec<StateId> = doc.states_in(None).map(|state| state.id).collect();
    if states_ok && root_states.len() == state_texts.len() {
        let mut qml = (*doc.qml).clone();
        qml.single_state = states_member.is_some_and(|member| {
            matches!(
                member.kind,
                MemberKind::Property {
                    value: Value::Object(_),
                    ..
                }
            )
        });
        for (id, (raw, column)) in root_states.into_iter().zip(state_texts) {
            if let Some(canonical) = super::write::state_text(&doc, id, 2) {
                qml.states.insert(id, (raw.to_string(), column, canonical));
            }
        }
        doc.qml = Arc::new(qml);
    }
    // Members and objects as written, to write back the same way while the editor would
    // still write the same for them.
    {
        let mut qml = (*doc.qml).clone();
        qml.compact = compact.into_iter().collect();
        doc.qml = Arc::new(qml);
        let (runs, items) = super::write::capture(&doc);
        let mut qml = (*doc.qml).clone();
        for ((id, run), text) in runs {
            if let Some(kept) = qml.items.get_mut(&id).and_then(|l| l.runs.get_mut(run)) {
                kept.canonical = Some(text);
            }
        }
        for (id, text) in items {
            if let Some(kept) = qml.compact.get_mut(&id) {
                kept.canonical = Some(text);
            }
        }
        doc.qml = Arc::new(qml);
    }
    Ok(Loaded {
        document: doc,
        warnings,
        offsets,
    })
}

/// Where each item's type name starts in `text`.
/// Whether an object is written as the editor writes it: `Type {` alone on its first line
/// and its closing brace alone on its last, as far in as the object starts.
fn in_editor_style(text: &str, type_name: &str, source: &str) -> bool {
    let (Some((first, _)), Some((_, last))) = (text.split_once('\n'), text.rsplit_once('\n'))
    else {
        return false;
    };
    let indent = line_prefix(text, source);
    // The editor writes an empty object as `Type {}`.
    let body = &text[text.find('{').map_or(0, |n| n + 1)..text.rfind('}').unwrap_or(0).max(1)];
    !body.trim().is_empty()
        && first.trim_end() == format!("{type_name} {{")
        && indent.is_some_and(|indent| last == format!("{indent}}}"))
}

/// The whitespace before `part` on its line in `source`, or `None` if other text is there.
fn line_prefix<'a>(part: &str, source: &'a str) -> Option<&'a str> {
    let at = part.as_ptr() as usize - source.as_ptr() as usize;
    let start = source[..at].rfind('\n').map_or(0, |n| n + 1);
    let prefix = &source[start..at];
    prefix.chars().all(|c| c == ' ' || c == '\t').then_some(prefix)
}

/// Text written back as it was read while the editor would still write the same for it:
/// see [`ItemLayout::runs`] and [`QmlSource::compact`].
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    /// The text, from the start of its line when only whitespace is before it there.
    pub raw: String,
    /// Whether `raw` starts at the start of its line.
    pub whole_lines: bool,
    /// The column the text starts at, to re-indent it when it does not start a line.
    pub column: usize,
    /// What the editor writes for it, as worked out after reading.
    pub canonical: Option<String>,
}

impl Kept {
    fn new(text: &str, column: usize, source: &str) -> Self {
        match line_prefix(text, source) {
            Some(prefix) => Self {
                raw: format!("{prefix}{text}"),
                whole_lines: true,
                column,
                canonical: None,
            },
            None => Self {
                raw: text.to_string(),
                whole_lines: false,
                column,
                canonical: None,
            },
        }
    }
}

/// Objects not in the editor's style.
fn collect_compact(draft: &Draft<'_>, out: &mut Vec<(ItemId, Kept)>) {
    if let Some(kept) = &draft.compact {
        out.push((draft.id, kept.clone()));
    }
    for child in &draft.children {
        collect_compact(child, out);
    }
}

fn collect_offsets(draft: &Draft<'_>, text: &str, out: &mut HashMap<ItemId, usize>) {
    out.insert(
        draft.id,
        draft.type_name.as_ptr() as usize - text.as_ptr() as usize,
    );
    for child in &draft.children {
        collect_offsets(child, text, out);
    }
}

/// `raw` with up to `column` characters of indentation taken off its continuation lines,
/// so a multi-line value does not depend on how deeply its item was nested. Writing adds
/// the new depth back.
pub(super) fn dedent(raw: &str, column: usize) -> String {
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

/// Reads a `StateGroup`'s states and transitions into the document, in its group. What
/// the model cannot hold is kept as text, as for the root's.
#[allow(clippy::too_many_arguments)]
fn read_group(
    group: ItemId,
    states_member: Option<&Member<'_>>,
    transitions_member: Option<&Member<'_>>,
    text: &str,
    doc: &mut SceneDocument,
    source: &mut QmlSource,
    id_of: &impl Fn(&str) -> Option<ItemId>,
    timeline_names: &HashMap<String, bool>,
    warnings: &mut Vec<String>,
) -> Result<(), LoadError> {
    let group_name = doc.item(group).map(|i| i.name.clone()).unwrap_or_default();
    let mut states_ok = true;
    if let Some(member) = states_member {
        let mut changes = Vec::new();
        let read = read_states(member, doc, id_of, timeline_names, &mut changes).filter(|_| {
            // Timeline bindings are only read for the root's states.
            changes
                .iter()
                .all(|(_, c)| c.frames.is_empty() && c.enabled.is_empty() && c.running.is_empty())
        });
        match read {
            Some(states) => {
                let mut extends = Vec::new();
                for (mut state, extend) in states {
                    // Ids follow from names, which only need to be unique in the group.
                    state.id = StateId::from_qml_name(&format!("{group_name}/{}", state.name));
                    state.group = Some(group);
                    state.extend = None;
                    extends.push((state.id, extend));
                    let index = doc.states.len();
                    doc.apply(Op::AddState { state, index })?;
                }
                for (id, extend) in extends {
                    let Some(extend) = extend else { continue };
                    let state = doc.state(id).expect("added above").clone();
                    let edit = doc
                        .find_state_in(Some(group), &extend)
                        .map(|base| Op::EditState {
                            id,
                            name: state.name,
                            when: state.when,
                            extend: Some(base.id),
                        });
                    if !edit.is_some_and(|edit| doc.apply(edit).is_ok()) {
                        states_ok = false;
                    }
                }
                if !states_ok {
                    doc.states.retain(|s| s.group != Some(group));
                }
            }
            None => states_ok = false,
        }
        if !states_ok {
            preserve(source, group, Entry::States, member);
            warnings.push(format!(
                "Line {}: the states of {group_name} use features the editor cannot edit yet, \
                 so they are kept as text and not listed.",
                line_of(text, member.text)
            ));
        }
    }
    if let Some(member) = transitions_member {
        let state_of = |name: &str| doc.find_state_in(Some(group), name).map(|state| state.id);
        match read_transitions(member, doc, states_ok, &state_of, id_of) {
            Some(transitions) => {
                for (mut transition, raw, column) in transitions {
                    transition.group = Some(group);
                    source
                        .transitions
                        .insert(transition.id, (transition.clone(), raw, column));
                    let index = doc.transitions.len();
                    doc.apply(Op::AddTransition { transition, index })?;
                }
            }
            None => {
                preserve(source, group, Entry::Transitions, member);
                warnings.push(format!(
                    "Line {}: the transitions of {group_name} use features the editor cannot \
                     edit yet, so they are kept as text and not listed.",
                    line_of(text, member.text)
                ));
            }
        }
    }
    Ok(())
}

type Pending = Vec<(ItemId, Vec<(Connection, String, usize)>)>;

/// A `StateGroup` item with its `states` and `transitions` members, read once every item
/// exists.
type GroupMembers<'a> = (ItemId, Option<&'a Member<'a>>, Option<&'a Member<'a>>);

#[allow(clippy::too_many_arguments)]
fn insert<'a>(
    mut draft: Draft<'a>,
    parent: ItemId,
    doc: &mut SceneDocument,
    source: &mut QmlSource,
    id_of: &impl Fn(&str) -> Option<ItemId>,
    pending: &mut Pending,
    groups: &mut Vec<GroupMembers<'a>>,
) -> Result<(), LoadError> {
    if draft.states.is_some() || draft.transitions.is_some() {
        groups.push((draft.id, draft.states, draft.transitions));
    }
    let mut item = Item::new(draft.type_name, draft.name.clone().expect("assigned"));
    item.id = draft.id;
    item.custom = draft.custom.clone();
    item.effect = draft.effect.clone();
    pending.push((draft.id, std::mem::take(&mut draft.connections)));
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
        insert(child, draft.id, doc, source, id_of, pending, groups)?;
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
        view_path: draft.view_path.clone(),
        elements: (draft.type_name == crate::list_model::LIST_MODEL)
            .then(|| draft.elements.clone()),
        elements_read: draft.elements.clone(),
        delegate: draft.delegate.clone(),
        slots: draft.slots.clone(),
        runs: draft.runs.clone(),
        inline_model: draft.inline_model.clone(),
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

fn draft<'a>(
    object: &'a Object<'a>,
    types: &TypeRegistry,
    is_root: bool,
    source: &'a str,
) -> Draft<'a> {
    let info = types.get(object.type_name).expect("callers check the type");
    let is_group = object.type_name == crate::document::STATE_GROUP;
    let mut draft = Draft {
        type_name: object.type_name,
        name: None,
        props: Vec::new(),
        entries: Vec::new(),
        children: Vec::new(),
        states: None,
        extras: Vec::new(),
        gradient: None,
        view_path: None,
        elements: Vec::new(),
        delegate: None,
        slots: Vec::new(),
        inline_model: None,
        default_state: None,
        transitions: None,
        timelines: Vec::new(),
        custom: Vec::new(),
        effect: None,
        connections: Vec::new(),
        compact: None,
        runs: Vec::new(),
        id: ItemId::new(),
        implicit: false,
    };
    // Where each node's entries start, to find the entries of members written together.
    let mut spans: Vec<(&'a Node<'a>, usize)> = Vec::new();
    for node in &object.nodes {
        spans.push((node, draft.entries.len()));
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
            MemberKind::Object(child) if is_root && tl::is_timeline(child.type_name) => {
                let index = draft.timelines.len();
                let id = TimelineId::from_qml(tl::object_name(child), index);
                draft.timelines.push((child, member, id));
                draft.entries.push(DraftEntry::Done(Entry::Timeline(id)));
                draft.entries.extend(trailing_entry(member));
            }
            MemberKind::Object(child)
                if draft.effect.is_none() && super::effects::is_design_effect(child.type_name) =>
            {
                match super::effects::read_effect(child) {
                    Some(effect) => {
                        draft.effect = Some(effect.clone());
                        draft.entries.push(DraftEntry::Done(Entry::Effect {
                            read: effect,
                            text: format!("{}{}", member.text, member.trailing),
                            column: member.column,
                        }));
                    }
                    None => draft.entries.push(text_entry(member)),
                }
            }
            MemberKind::Object(child) if cn::is_connections(child.type_name) => {
                let text = format!("{}{}", member.text, member.trailing);
                let id = ConnectionId::from_qml(&text, draft.connections.len());
                match cn::read_connection(child, id) {
                    Some(connection) => {
                        draft.connections.push((connection, text, member.column));
                        draft.entries.push(DraftEntry::Done(Entry::Connection(id)));
                    }
                    None => draft.entries.push(text_entry(member)),
                }
            }
            MemberKind::Object(child)
                if draft.type_name == crate::list_model::LIST_MODEL
                    && child.type_name == "ListElement" =>
            {
                match crate::list_model::read_element(child) {
                    Some(element) => {
                        draft.elements.push(element);
                        draft.entries.push(DraftEntry::Done(Entry::Element {
                            text: format!("{}{}", member.text, member.trailing),
                            column: member.column,
                        }));
                    }
                    None => draft.entries.push(text_entry(member)),
                }
            }
            // A Repeater's default property is its delegate: `Repeater { Text { ... } }`.
            MemberKind::Object(_)
                if draft.type_name.rsplit('.').next() == Some("Repeater")
                    && draft.delegate.is_none() =>
            {
                let read = dedent(member.text, member.column);
                draft.delegate = Some(read.clone());
                draft.entries.push(DraftEntry::Done(Entry::Delegate {
                    read,
                    text: format!("{}{}", member.text, member.trailing),
                    column: member.column,
                }));
            }
            MemberKind::Object(child)
                if types.get(child.type_name).is_some()
                    && !crate::controls::is_popup(child.type_name) =>
            {
                let mut child_draft = self::draft(child, types, false, source);
                if !in_editor_style(member.text, child.type_name, source) {
                    child_draft.compact = Some(Kept::new(member.text, member.column, source));
                }
                draft.children.push(child_draft);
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
            MemberKind::Property { name: "states", .. }
                if (is_root || is_group) && draft.states.is_none() =>
            {
                draft.states = Some(member);
                draft.entries.push(DraftEntry::Done(Entry::States));
                draft.entries.extend(trailing_entry(member));
            }
            MemberKind::Property { name: "state", .. }
                if is_root && draft.default_state.is_none() =>
            {
                draft.default_state = Some(member);
                draft.entries.push(DraftEntry::Done(Entry::DefaultState));
            }
            MemberKind::Property {
                name: "transitions",
                ..
            } if (is_root || is_group) && draft.transitions.is_none() => {
                draft.transitions = Some(member);
                draft.entries.push(DraftEntry::Done(Entry::Transitions));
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
                            let read = dedent(raw, inner_member.column);
                            draft.extras.push((inner_name.clone(), read.clone()));
                            draft.entries.push(DraftEntry::Done(Entry::Extra {
                                text: format!("{inner_name}: {raw}{}", inner_member.trailing),
                                column: inner_member.column,
                                name: inner_name,
                                read,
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
                let read = dedent(raw, member.column);
                draft.extras.push((name.to_string(), read.clone()));
                draft.entries.push(DraftEntry::Done(Entry::Extra {
                    name: name.to_string(),
                    read,
                    text: format!("{}{}", member.text, member.trailing),
                    column: member.column,
                }));
            }
            // A window's or page's `header: ToolBar { ... }` and the like, and a control's
            // `background: Rectangle { ... }` and `contentItem: ...`, are kept as text and
            // drawn on the canvas where they go.
            MemberKind::Property {
                name:
                    name @ ("header" | "footer" | "menuBar" | "background" | "contentItem"
                    | "initialItem"),
                value: Value::Object(_),
            } if matches!(*name, "background" | "contentItem")
                || (*name == "initialItem"
                    && draft.type_name.rsplit('.').next() == Some("StackView"))
                || matches!(
                    draft.type_name.rsplit('.').next(),
                    Some("ApplicationWindow" | "Page")
                ) =>
            {
                let source = member
                    .text
                    .split_once(':')
                    .map_or("", |(_, rest)| rest.trim_start());
                draft
                    .slots
                    .push((name.to_string(), dedent(source, member.column)));
                draft.entries.push(text_entry(member));
            }
            // A Loader's `sourceComponent: Type { ... }` is kept like a view's delegate: a
            // document of its own that the canvas draws, written back as it was.
            MemberKind::Property {
                name: "delegate" | "sourceComponent",
                value: Value::Object(_),
            } if draft.delegate.is_none()
                && (member_name(member) == "delegate"
                    || draft.type_name.rsplit('.').next() == Some("Loader")) =>
            {
                let source = member
                    .text
                    .split_once(':')
                    .map_or("", |(_, rest)| rest.trim_start());
                let read = dedent(source, member.column);
                draft.delegate = Some(read.clone());
                draft.entries.push(DraftEntry::Done(Entry::Delegate {
                    read,
                    text: format!("{}{}", member.text, member.trailing),
                    column: member.column,
                }));
            }
            MemberKind::Property {
                name: "model",
                value: Value::Object(object),
            } if draft.inline_model.is_none() => match crate::list_model::read_model(object) {
                Some(elements) => {
                    draft.inline_model = Some(elements.clone());
                    draft.entries.push(DraftEntry::Done(Entry::InlineModel {
                        read: elements,
                        text: format!("{}{}", member.text, member.trailing),
                        column: member.column,
                    }));
                }
                None => draft.entries.push(text_entry(member)),
            },
            MemberKind::Property {
                name: "path",
                value: Value::Object(object),
            } if draft.type_name == "PathView" => match read_view_path(object) {
                Some(path) if draft.view_path.is_none() => {
                    draft.view_path = Some(path.clone());
                    draft.entries.push(DraftEntry::Done(Entry::ViewPath {
                        read: path,
                        text: format!("{}{}", member.text, member.trailing),
                        column: member.column,
                    }));
                }
                _ => draft.entries.push(text_entry(member)),
            },
            MemberKind::Property {
                name: "gradient",
                value: Value::Object(object),
            } => match read_gradient(object) {
                Some(gradient) if draft.gradient.is_none() => {
                    draft.gradient = Some(gradient.clone());
                    draft.entries.push(DraftEntry::Done(Entry::Gradient {
                        read: gradient,
                        text: format!("{}{}", member.text, member.trailing),
                        column: member.column,
                    }));
                }
                _ => draft.entries.push(text_entry(member)),
            },
            MemberKind::Other => match CustomProperty::parse(member.text) {
                Some(mut property) => {
                    if let Some(value) = &mut property.value {
                        value.source = dedent(&value.source, member.column);
                    }
                    draft.custom.push(property.clone());
                    draft.entries.push(DraftEntry::Done(Entry::Custom {
                        name: property.name.clone(),
                        read: property,
                        text: format!("{}{}", member.text, member.trailing),
                        column: member.column,
                    }));
                }
                None => draft.entries.push(text_entry(member)),
            },
            _ => draft.entries.push(text_entry(member)),
        }
    }
    mark_runs(&mut draft, &spans, source);
    draft
}

/// Marks what is written back as it was while unchanged: members written together on
/// one line (`x: 1; y: 2`), group blocks (`font { bold: true }`), every other member
/// (so `id : x`, `width: 10;` and trailing comments stay) except plain child objects, and
/// comments. Records their text and puts markers around their entries.
fn mark_runs<'a>(draft: &mut Draft<'a>, spans: &[(&'a Node<'a>, usize)], source: &'a str) {
    let offset = |part: &str| part.as_ptr() as usize - source.as_ptr() as usize;
    let end = |member: &Member<'_>| offset(member.text) + member.text.len();
    let member = |span: usize| match spans.get(span).map(|s| s.0) {
        Some(Node::Member(member)) => Some(member),
        _ => None,
    };
    let total = draft.entries.len();
    let entry_end = |span: usize| spans.get(span + 1).map_or(total, |s| s.1);
    // (first span, last span, text) of each run.
    let mut runs: Vec<(usize, usize, Kept)> = Vec::new();
    let mut ix = 0;
    while ix < spans.len() {
        let (node, start) = spans[ix];
        let first = match node {
            Node::Comment { text, column } => {
                runs.push((ix, ix, Kept::new(text, *column, source)));
                ix += 1;
                continue;
            }
            Node::Blank => {
                ix += 1;
                continue;
            }
            Node::Member(member) => member,
        };
        let mut last = ix;
        while let Some(next) = member(last + 1) {
            let prev = member(last).expect("members only");
            if source[end(prev)..offset(next.text)].contains('\n') {
                break;
            }
            last += 1;
        }
        // A child object alone is kept by its own members.
        let plain_child = last == ix
            && first.trailing.is_empty()
            && matches!(draft.entries[start..entry_end(ix)], [DraftEntry::Done(Entry::Child)]);
        if !plain_child {
            let b = member(last).expect("members only");
            let mut stop = end(b) + b.trailing.len();
            // A `;` after the last member, as in `visible: true;`.
            if b.trailing.is_empty() {
                let rest = &source[stop..];
                let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
                if rest[gap..].starts_with(';') {
                    stop += gap + 1;
                }
            }
            let text = &source[offset(first.text)..stop];
            runs.push((ix, last, Kept::new(text, first.column, source)));
        }
        ix = last + 1;
    }
    // From the back, so earlier indices stay put.
    for (run, (first, last, _)) in runs.iter().enumerate().rev() {
        let (start, stop) = (spans[*first].1, entry_end(*last));
        if start == stop {
            continue;
        }
        draft
            .entries
            .insert(stop, DraftEntry::Done(Entry::RunEnd(run)));
        draft
            .entries
            .insert(start, DraftEntry::Done(Entry::RunStart));
    }
    draft.runs = runs.into_iter().map(|(_, _, kept)| kept).collect();
}

/// A `Path` of `PathLine`, `PathQuad` and `PathCubic` with number literals. `None` for
/// anything else, which stays as text.
fn read_view_path(object: &Object<'_>) -> Option<crate::view_path::ViewPath> {
    use crate::view_path::{PathSegment, ViewPath};
    if object.type_name.rsplit('.').next() != Some("Path") {
        return None;
    }
    let numbers = |nodes: &[Node<'_>]| -> Option<Vec<(String, f64)>> {
        let mut out = Vec::new();
        for node in nodes {
            match node {
                Node::Member(Member {
                    kind:
                        MemberKind::Property {
                            name,
                            value: Value::Expr(raw),
                        },
                    ..
                }) => out.push((name.to_string(), raw.trim().parse::<f64>().ok()?)),
                Node::Member(_) => return None,
                _ => {}
            }
        }
        Some(out)
    };
    let mut path = ViewPath {
        start_x: 0.,
        start_y: 0.,
        segments: Vec::new(),
    };
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        match &member.kind {
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } => {
                let value = raw.trim().parse::<f64>().ok()?;
                match *name {
                    "startX" => path.start_x = value,
                    "startY" => path.start_y = value,
                    _ => return None,
                }
            }
            MemberKind::Object(element) => {
                let props = numbers(&element.nodes)?;
                let get = |name: &str| {
                    props
                        .iter()
                        .find(|(n, _)| n == name)
                        .map_or(0., |(_, v)| *v)
                };
                let known: &[&str] = match element.type_name.rsplit('.').next()? {
                    "PathLine" => &["x", "y"],
                    "PathQuad" => &["x", "y", "controlX", "controlY"],
                    "PathCubic" => &["x", "y", "control1X", "control1Y", "control2X", "control2Y"],
                    _ => return None,
                };
                if props.iter().any(|(n, _)| !known.contains(&n.as_str())) {
                    return None;
                }
                path.segments
                    .push(match element.type_name.rsplit('.').next()? {
                        "PathLine" => PathSegment::Line {
                            x: get("x"),
                            y: get("y"),
                        },
                        "PathQuad" => PathSegment::Quad {
                            x: get("x"),
                            y: get("y"),
                            control_x: get("controlX"),
                            control_y: get("controlY"),
                        },
                        _ => PathSegment::Cubic {
                            x: get("x"),
                            y: get("y"),
                            control1_x: get("control1X"),
                            control1_y: get("control1Y"),
                            control2_x: get("control2X"),
                            control2_y: get("control2Y"),
                        },
                    });
            }
            _ => return None,
        }
    }
    (!path.segments.is_empty()).then_some(path)
}

/// `Gradient { orientation: Gradient.Horizontal; GradientStop { position: 0; color: "red" } }`,
/// or a Qt Quick Shapes `LinearGradient`, `RadialGradient` or `ConicalGradient` with its
/// geometry.
fn read_gradient(object: &Object<'_>) -> Option<Gradient> {
    let type_name = object.type_name.rsplit('.').next()?;
    let mut props: Vec<(&str, Expr)> = Vec::new();
    let mut gradient = Gradient {
        horizontal: false,
        stops: Vec::new(),
        kind: GradientKind::Plain,
    };
    for node in &object.nodes {
        let Node::Member(member) = node else { continue };
        match &member.kind {
            MemberKind::Property {
                name: "orientation",
                value: Value::Expr(raw),
            } => gradient.horizontal = raw.trim().ends_with("Horizontal"),
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } => props.push((name, Expr::new(raw.trim()))),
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
    let prop = |name: &str, default: &str| {
        props
            .iter()
            .find(|(n, _)| *n == name)
            .map_or_else(|| Expr::new(default), |(_, e)| e.clone())
    };
    gradient.kind = match type_name {
        "Gradient" => GradientKind::Plain,
        "LinearGradient" => GradientKind::Linear {
            x1: prop("x1", "0"),
            y1: prop("y1", "0"),
            x2: prop("x2", "0"),
            y2: prop("y2", "0"),
        },
        "RadialGradient" => GradientKind::Radial {
            center_x: prop("centerX", "0"),
            center_y: prop("centerY", "0"),
            center_radius: prop("centerRadius", "0"),
        },
        "ConicalGradient" => GradientKind::Conical {
            center_x: prop("centerX", "0"),
            center_y: prop("centerY", "0"),
            angle: prop("angle", "0"),
        },
        _ => return None,
    };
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
    for (object, _, _) in &draft.timelines {
        let (name, animations) = tl::declared_names(object);
        taken.extend(name.into_iter().chain(animations).map(str::to_string));
    }
    for (connection, _, _) in &draft.connections {
        if let Some(name) = &connection.name {
            if !taken.insert(name.clone()) {
                return Err(OpError::DuplicateName(name.clone()).into());
            }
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
    reserved: &dyn Fn(&str) -> bool,
) {
    if draft.name.is_none() {
        // `C.Button` is named like a `Button`.
        let unqualified = draft
            .type_name
            .rsplit('.')
            .next()
            .unwrap_or(draft.type_name);
        let mut base = unqualified.to_string();
        if let Some(first) = base.get(..1) {
            base.replace_range(..1, &first.to_ascii_lowercase());
        }
        let counter = counters.entry(base.clone()).or_insert(0);
        let name = loop {
            *counter += 1;
            let candidate = format!("{base}{counter}");
            if !taken.contains(&candidate) && !reserved(&candidate) {
                break candidate;
            }
        };
        taken.insert(name.clone());
        draft.name = Some(name);
        draft.implicit = true;
    }
    draft.id = ItemId::from_qml_id(draft.name.as_deref().expect("set above"));
    for child in &mut draft.children {
        assign_names(child, taken, counters, reserved);
    }
}

fn collect_ids(draft: &Draft<'_>, ids: &mut HashMap<String, ItemId>) {
    ids.insert(draft.name.clone().expect("assigned"), draft.id);
    for child in &draft.children {
        collect_ids(child, ids);
    }
}

/// The root's states with the name of the state each extends, or `None` if they use
/// anything the model cannot hold.
/// The text and column of each `State { ... }` in a `states: [ ... ]` list.
fn read_state_texts<'a>(member: &Member<'a>) -> Vec<(&'a str, usize)> {
    let nodes = match &member.kind {
        MemberKind::Property {
            value: Value::Array(nodes),
            ..
        } => nodes,
        // `states: State { ... }`: its closing brace is at the member's column.
        MemberKind::Property {
            value: Value::Object(_),
            ..
        } => {
            return member
                .text
                .split_once(':')
                .map(|(_, rest)| vec![(rest.trim_start(), member.column)])
                .unwrap_or_default();
        }
        _ => return Vec::new(),
    };
    nodes
        .iter()
        .filter_map(|node| match node {
            Node::Member(
                inner @ Member {
                    kind: MemberKind::Object(_),
                    ..
                },
            ) => Some((inner.text, inner.column)),
            _ => None,
        })
        .collect()
}

fn read_states(
    member: &Member<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
    timeline_names: &HashMap<String, bool>,
    timeline_changes: &mut Vec<(StateId, StateChanges)>,
) -> Option<Vec<(State, Option<String>)>> {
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
        let mut extend = None;
        let mut overrides = BTreeMap::new();
        let mut timelines = StateChanges::default();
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
                MemberKind::Property {
                    name: "extend",
                    value: Value::Expr(raw),
                } if extend.is_none() => extend = Some(unquote(raw.trim())?),
                MemberKind::Object(changes) if changes.type_name == "PropertyChanges" => {
                    read_changes(
                        changes,
                        doc,
                        id_of,
                        &mut overrides,
                        timeline_names,
                        &mut timelines,
                    )?;
                }
                _ => return None,
            }
        }
        let name = name.filter(|name| !name.trim().is_empty())?;
        if !names.insert(name.clone()) {
            return None;
        }
        let extend = extend.filter(|extend| !extend.is_empty());
        timeline_changes.push((StateId::from_qml_name(&name), timelines));
        states.push((
            State {
                id: StateId::from_qml_name(&name),
                name,
                when,
                extend: None,
                overrides,
                group: None,
            },
            extend,
        ));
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
    timeline_names: &HashMap<String, bool>,
    timelines: &mut StateChanges,
) -> Option<()> {
    // `target: timeline` binds a timeline to the state.
    let timeline_target = changes.nodes.iter().find_map(|node| match node {
        Node::Member(Member {
            kind:
                MemberKind::Property {
                    name: "target",
                    value: Value::Expr(raw),
                },
            ..
        }) => timeline_names
            .get(raw.trim())
            .map(|is_timeline| (raw.trim(), *is_timeline)),
        _ => None,
    });
    if let Some((target, is_timeline)) = timeline_target {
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
                    ..
                }) if *name != "target" => values.push((*name, raw.trim().to_string())),
                Node::Member(Member {
                    kind: MemberKind::Property { name: "target", .. },
                    trailing: "",
                    ..
                }) => {}
                _ => return None,
            }
        }
        return tl::read_state_change(target, &values, is_timeline, timelines);
    }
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

/// Turns the root's `entry` place back into `member`'s text, for content the model could
/// not take in.
fn preserve(source: &mut QmlSource, root: ItemId, entry: Entry, member: &Member<'_>) {
    let layout = source.items.get_mut(&root).expect("root layout exists");
    for slot in &mut layout.entries {
        if std::mem::discriminant(slot) == std::mem::discriminant(&entry) {
            *slot = Entry::Text {
                text: format!("{}{}", member.text, member.trailing),
                column: member.column,
            };
        }
    }
}

/// The root's transitions with each one's source text and column, or `None` if they use
/// anything the model cannot hold.
fn read_transitions(
    member: &Member<'_>,
    doc: &SceneDocument,
    states_ok: bool,
    state_of: &impl Fn(&str) -> Option<StateId>,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Option<Vec<(Transition, String, usize)>> {
    let MemberKind::Property { value, .. } = &member.kind else {
        return None;
    };
    let members: Vec<&Member<'_>> = match value {
        Value::Object(_) => vec![member],
        Value::Array(nodes) => nodes
            .iter()
            .filter(|node| !matches!(node, Node::Blank))
            .map(|node| match node {
                Node::Member(member @ Member { trailing: "", .. }) => Some(member),
                _ => None,
            })
            .collect::<Option<_>>()?,
        Value::Expr(_) => return None,
    };
    let mut out = Vec::new();
    let mut names = HashSet::new();
    for (index, member) in members.into_iter().enumerate() {
        let (object, text) = match &member.kind {
            MemberKind::Object(object) => (object, member.text),
            MemberKind::Property {
                name,
                value: Value::Object(object),
            } => {
                // `transitions: Transition { ... }`: the object's text starts after the name.
                let start = member.text.find(object.type_name).unwrap_or(name.len());
                (object, &member.text[start..])
            }
            _ => return None,
        };
        if object.type_name != "Transition" {
            return None;
        }
        let mut transition = Transition::new(None);
        for node in &object.nodes {
            let inner = match node {
                Node::Blank => continue,
                Node::Member(inner) if inner.trailing.is_empty() => inner,
                _ => return None,
            };
            match &inner.kind {
                MemberKind::Property {
                    name: "id",
                    value: Value::Expr(raw),
                } if transition.name.is_none() => {
                    let name = raw.trim().to_string();
                    if !is_valid_name(&name) || doc.find_by_name(&name).is_some() {
                        return None;
                    }
                    if !names.insert(name.clone()) {
                        return None;
                    }
                    transition.name = Some(name);
                }
                MemberKind::Property {
                    name: field @ ("from" | "to"),
                    value: Value::Expr(raw),
                } => {
                    let matched = read_state_match(&unquote(raw.trim())?, states_ok, state_of)?;
                    if *field == "from" {
                        transition.from = matched;
                    } else {
                        transition.to = matched;
                    }
                }
                MemberKind::Property {
                    name: "reversible",
                    value: Value::Expr(raw),
                } => {
                    transition.reversible = match raw.trim() {
                        "true" => true,
                        "false" => false,
                        _ => return None,
                    }
                }
                MemberKind::Object(animation) => {
                    read_animation(animation, 0, id_of, &mut transition.animations)?;
                }
                _ => return None,
            }
        }
        transition.id = TransitionId::from_qml(transition.name.as_deref(), index);
        out.push((transition, text.to_string(), member.column));
    }
    Some(out)
}

/// `"*"`, `""` (base) or a comma-separated list of state names.
fn read_state_match(
    text: &str,
    states_ok: bool,
    state_of: &impl Fn(&str) -> Option<StateId>,
) -> Option<StateMatch> {
    if text.trim() == "*" {
        return Some(StateMatch::Any);
    }
    let mut states = Vec::new();
    for name in text.split(',').map(str::trim) {
        let state = if name.is_empty() {
            None
        } else if states_ok {
            Some(state_of(name)?)
        } else {
            return None;
        };
        if !states.contains(&state) {
            states.push(state);
        }
    }
    Some(StateMatch::States(states))
}

/// Reads an animation starting `start` ms into the transition into `out`, flattening
/// parallel and sequential groups and pauses into delays. Returns when it ends.
fn read_animation(
    object: &Object<'_>,
    start: u32,
    id_of: &impl Fn(&str) -> Option<ItemId>,
    out: &mut Vec<Animation>,
) -> Option<u32> {
    let members = || {
        object
            .nodes
            .iter()
            .filter(|node| !matches!(node, Node::Blank))
            .map(|node| match node {
                Node::Member(member) if member.trailing.is_empty() => Some(member),
                _ => None,
            })
    };
    match object.type_name {
        "ParallelAnimation" | "SequentialAnimation" => {
            let sequential = object.type_name == "SequentialAnimation";
            let mut end = start;
            for member in members() {
                let MemberKind::Object(child) = &member?.kind else {
                    return None;
                };
                let child_start = if sequential { end } else { start };
                end = end.max(read_animation(child, child_start, id_of, out)?);
            }
            Some(end)
        }
        "PauseAnimation" => {
            let mut duration = None;
            for member in members() {
                match &member?.kind {
                    MemberKind::Property {
                        name: "duration",
                        value: Value::Expr(raw),
                    } if duration.is_none() => duration = Some(raw.trim().parse::<u32>().ok()?),
                    _ => return None,
                }
            }
            Some(start.saturating_add(duration.unwrap_or(Animation::DEFAULT_DURATION)))
        }
        name => {
            let kind = AnimationKind::from_qml_name(name)?;
            let mut target = None;
            let mut properties: Option<Vec<String>> = None;
            let mut duration = None;
            let mut easing = None;
            let mut read_easing = |name: &str, raw: &str| -> Option<()> {
                if easing.is_some() {
                    return None;
                }
                easing = Some(match name {
                    "type" => Easing::Type(raw.trim().strip_prefix("Easing.")?.to_string()),
                    "bezierCurve" => Easing::Bezier(read_numbers(raw)?),
                    _ => return None,
                });
                Some(())
            };
            for member in members() {
                match &member?.kind {
                    MemberKind::Property {
                        name: "target",
                        value: Value::Expr(raw),
                    } if target.is_none() => target = Some(id_of(raw.trim())?),
                    MemberKind::Property {
                        name: "targets",
                        value: Value::Expr(raw),
                    } if target.is_none() => {
                        let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
                        target = Some(id_of(inner)?);
                    }
                    MemberKind::Property {
                        name: "property" | "properties",
                        value: Value::Expr(raw),
                    } if properties.is_none() => {
                        let names: Vec<String> = unquote(raw.trim())?
                            .split(',')
                            .map(|name| name.trim().to_string())
                            .collect();
                        if names.iter().any(String::is_empty) {
                            return None;
                        }
                        properties = Some(names);
                    }
                    MemberKind::Property {
                        name: "duration",
                        value: Value::Expr(raw),
                    } if duration.is_none() => duration = Some(raw.trim().parse::<u32>().ok()?),
                    MemberKind::Property {
                        name,
                        value: Value::Expr(raw),
                    } if name.starts_with("easing.") => read_easing(&name["easing.".len()..], raw)?,
                    MemberKind::Group {
                        name: "easing",
                        nodes,
                    } => {
                        for node in nodes {
                            match node {
                                Node::Blank => {}
                                Node::Member(Member {
                                    kind:
                                        MemberKind::Property {
                                            name,
                                            value: Value::Expr(raw),
                                        },
                                    trailing: "",
                                    ..
                                }) => read_easing(name, raw)?,
                                _ => return None,
                            }
                        }
                    }
                    _ => return None,
                }
            }
            let duration = duration.unwrap_or(Animation::DEFAULT_DURATION);
            for property in properties.unwrap_or_else(|| vec![String::new()]) {
                out.push(Animation {
                    kind,
                    target,
                    property,
                    delay: start,
                    duration,
                    easing: easing.clone().unwrap_or_default(),
                });
            }
            Some(start.saturating_add(duration))
        }
    }
}

/// `[0.25, 0.1, 0.25, 1, 1, 1]`.
fn read_numbers(raw: &str) -> Option<Vec<f64>> {
    let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    inner
        .split(',')
        .map(|n| n.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect()
}
