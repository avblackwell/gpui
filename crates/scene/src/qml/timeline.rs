//! Reading and writing `Timeline` objects (QtQuick.Timeline) and the `PropertyChanges`
//! that bind them to states.

use std::collections::HashMap;

use super::syntax::{Member, MemberKind, Node, Object, Value};
use super::{format_number, format_value, parse_value, quote, unquote};
use crate::document::is_valid_name;
use crate::{
    Easing, Expr, ItemId, Keyframe, KeyframeGroup, PropValue, SceneDocument, StateId,
    StateTimeline, Timeline, TimelineAnimation, TimelineId,
};

/// The import a file needs for `Timeline` objects.
pub(crate) const IMPORT: &str = "import QtQuick.Timeline 1.0";

/// Whether an object type is a timeline, possibly qualified.
pub(crate) fn is_timeline(type_name: &str) -> bool {
    type_name == "Timeline" || type_name.ends_with(".Timeline")
}

fn members<'a>(nodes: &'a [Node<'a>]) -> impl Iterator<Item = Option<&'a Member<'a>>> {
    nodes
        .iter()
        .filter(|node| !matches!(node, Node::Blank))
        .map(|node| match node {
            Node::Member(member) if member.trailing.is_empty() => Some(member),
            _ => None,
        })
}

fn expr<'a>(member: &'a Member<'a>, wanted: &str) -> Option<&'a str> {
    match &member.kind {
        MemberKind::Property {
            name,
            value: Value::Expr(raw),
        } if *name == wanted => Some(raw.trim()),
        _ => None,
    }
}

fn number(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

fn boolean(raw: &str) -> Option<bool> {
    match raw.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// The `id` of an object, without reading the rest.
pub(crate) fn object_name<'a>(object: &'a Object<'a>) -> Option<&'a str> {
    object.nodes.iter().find_map(|node| match node {
        Node::Member(member) => expr(member, "id"),
        _ => None,
    })
}

/// The ids a timeline object declares: its own and its animations', for name lookups
/// before the timeline itself is read.
pub(crate) fn declared_names<'a>(object: &'a Object<'a>) -> (Option<&'a str>, Vec<&'a str>) {
    let mut animations = Vec::new();
    for node in &object.nodes {
        let Node::Member(Member {
            kind:
                MemberKind::Property {
                    name: "animations",
                    value,
                },
            ..
        }) = node
        else {
            continue;
        };
        match value {
            Value::Object(object) => animations.extend(object_name(object)),
            Value::Array(nodes) => {
                for node in nodes {
                    if let Node::Member(Member {
                        kind: MemberKind::Object(object),
                        ..
                    }) = node
                    {
                        animations.extend(object_name(object));
                    }
                }
            }
            Value::Expr(_) => {}
        }
    }
    (object_name(object), animations)
}

fn read_easing(name: &str, raw: &str, easing: &mut Option<Easing>) -> Option<()> {
    if easing.is_some() {
        return None;
    }
    *easing = Some(match name {
        "type" => Easing::Type(raw.trim().strip_prefix("Easing.")?.to_string()),
        "bezierCurve" => Easing::Bezier(read_numbers(raw)?),
        _ => return None,
    });
    Some(())
}

/// `[0.25, 0.1, 0.25, 1, 1, 1]`.
pub(crate) fn read_numbers(raw: &str) -> Option<Vec<f64>> {
    let inner = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(number)
        .collect()
}

fn read_keyframe(
    object: &Object<'_>,
    kind: Option<crate::PropKind>,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Option<Keyframe> {
    if object.type_name != "Keyframe" {
        return None;
    }
    let mut frame = None;
    let mut value = None;
    let mut easing = None;
    for member in members(&object.nodes) {
        let member = member?;
        match &member.kind {
            MemberKind::Property {
                name: "frame",
                value: Value::Expr(raw),
            } if frame.is_none() => frame = Some(number(raw)?),
            MemberKind::Property {
                name: "value",
                value: Value::Expr(raw),
            } if value.is_none() => {
                value = Some(match kind {
                    Some(kind) => parse_value(kind, raw, id_of),
                    None => PropValue::Binding(Expr::new(raw.trim())),
                })
            }
            MemberKind::Property {
                name,
                value: Value::Expr(raw),
            } if name.starts_with("easing.") => {
                read_easing(&name["easing.".len()..], raw, &mut easing)?
            }
            MemberKind::Group {
                name: "easing",
                nodes,
            } => {
                for inner in members(nodes) {
                    match &inner?.kind {
                        MemberKind::Property {
                            name,
                            value: Value::Expr(raw),
                        } => read_easing(name, raw, &mut easing)?,
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    Some(Keyframe {
        frame: frame?,
        value: value?,
        easing: easing.unwrap_or_default(),
    })
}

fn read_group(
    object: &Object<'_>,
    doc: &SceneDocument,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Option<KeyframeGroup> {
    let mut target = None;
    let mut property = None;
    let mut keyframes = Vec::new();
    for member in members(&object.nodes) {
        let member = member?;
        match &member.kind {
            MemberKind::Property {
                name: "target",
                value: Value::Expr(raw),
            } if target.is_none() => target = Some(id_of(raw.trim())?),
            MemberKind::Property {
                name: "property",
                value: Value::Expr(raw),
            } if property.is_none() => property = Some(unquote(raw.trim())?),
            MemberKind::Object(keyframe) => keyframes.push(keyframe),
            _ => return None,
        }
    }
    let (target, property) = (target?, property?);
    if property.is_empty() {
        return None;
    }
    let kind = doc
        .type_info(target)
        .and_then(|info| info.prop(&property))
        .map(|spec| spec.kind);
    let mut group = KeyframeGroup::new(target, property);
    for keyframe in keyframes {
        group.keyframes.push(read_keyframe(keyframe, kind, id_of)?);
    }
    let count = group.keyframes.len();
    group.sort();
    // Two keyframes on one frame cannot be written back as they were.
    (group.keyframes.len() == count).then_some(group)
}

/// `root.state = "name"` or `state = "name"`, optionally in braces and with a semicolon.
fn read_finished(raw: &str, state_of: &impl Fn(&str) -> Option<StateId>) -> Option<StateId> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('{')
        .and_then(|r| r.strip_suffix('}'))
        .unwrap_or(raw)
        .trim()
        .trim_end_matches(';')
        .trim();
    let (target, value) = raw.split_once('=')?;
    let target = target.trim();
    if !(target == "state" || target.ends_with(".state")) {
        return None;
    }
    state_of(&unquote(value.trim())?)
}

fn read_animation(
    object: &Object<'_>,
    state_of: &impl Fn(&str) -> Option<StateId>,
) -> Option<TimelineAnimation> {
    if object.type_name != "TimelineAnimation" {
        return None;
    }
    let mut animation = TimelineAnimation::new("", 0., 0.);
    let mut name = None;
    for member in members(&object.nodes) {
        let member = member?;
        let MemberKind::Property {
            name: field,
            value: Value::Expr(raw),
        } = &member.kind
        else {
            return None;
        };
        match *field {
            "id" if name.is_none() => name = Some(raw.trim().to_string()),
            "from" => animation.from = number(raw)?,
            "to" => animation.to = number(raw)?,
            "duration" => animation.duration = raw.trim().parse().ok()?,
            "loops" => {
                animation.loops = match raw.trim() {
                    "Animation.Infinite" | "-1" => -1,
                    other => other.parse().ok().filter(|n: &i32| *n >= 0)?,
                }
            }
            "pingPong" => animation.ping_pong = boolean(raw)?,
            "running" => animation.running = boolean(raw)?,
            "onFinished" => animation.finished_state = Some(read_finished(raw, state_of)?),
            _ => return None,
        }
    }
    animation.name = name.filter(|n| is_valid_name(n))?;
    Some(animation)
}

/// A timeline object as the model, or `None` if it uses anything the model cannot hold.
pub(crate) fn read_timeline(
    object: &Object<'_>,
    index: usize,
    doc: &SceneDocument,
    state_of: &impl Fn(&str) -> Option<StateId>,
    id_of: &impl Fn(&str) -> Option<ItemId>,
) -> Option<Timeline> {
    let name = object_name(object).filter(|n| is_valid_name(n))?;
    let mut timeline = Timeline::new(name);
    timeline.id = TimelineId::from_qml(Some(name), index);
    let mut seen_id = false;
    for member in members(&object.nodes) {
        let member = member?;
        match &member.kind {
            MemberKind::Property {
                name: "id",
                value: Value::Expr(_),
            } if !seen_id => seen_id = true,
            MemberKind::Property {
                name: "startFrame",
                value: Value::Expr(raw),
            } => timeline.start_frame = number(raw)?,
            MemberKind::Property {
                name: "endFrame",
                value: Value::Expr(raw),
            } => timeline.end_frame = number(raw)?,
            MemberKind::Property {
                name: "enabled",
                value: Value::Expr(raw),
            } => timeline.enabled = boolean(raw)?,
            MemberKind::Property {
                name: "currentFrame",
                value: Value::Expr(raw),
            } if timeline.frame_binding.is_none() => {
                timeline.frame_binding = Some(Expr::new(super::read::dedent(raw, member.column)))
            }
            MemberKind::Property {
                name: "animations",
                value,
            } if timeline.animations.is_empty() => match value {
                Value::Object(object) => {
                    timeline.animations.push(read_animation(object, state_of)?)
                }
                Value::Array(nodes) => {
                    for member in members(nodes) {
                        let MemberKind::Object(object) = &member?.kind else {
                            return None;
                        };
                        timeline.animations.push(read_animation(object, state_of)?);
                    }
                }
                Value::Expr(_) => return None,
            },
            MemberKind::Object(group) if group.type_name == "KeyframeGroup" => {
                let group = read_group(group, doc, id_of)?;
                if timeline.group(group.target, &group.property).is_some() {
                    return None;
                }
                timeline.groups.push(group);
            }
            _ => return None,
        }
    }
    Some(timeline)
}

/// What one state's `PropertyChanges` say about timelines, before they are read.
#[derive(Default)]
pub(crate) struct StateChanges {
    /// Timeline name to the frame it holds.
    pub frames: HashMap<String, f64>,
    /// Timeline names the state enables.
    pub enabled: Vec<String>,
    /// Animation names the state runs.
    pub running: Vec<String>,
}

/// Reads `PropertyChanges { target: <timeline or animation>; ... }` into `changes`.
/// `kind_of` says whether a name is a timeline (`true`) or an animation (`false`).
pub(crate) fn read_state_change(
    target: &str,
    values: &[(&str, String)],
    is_timeline: bool,
    changes: &mut StateChanges,
) -> Option<()> {
    for (name, raw) in values {
        match (is_timeline, *name) {
            (true, "enabled") => {
                if !boolean(raw)? {
                    return None;
                }
                changes.enabled.push(target.to_string());
            }
            (true, "currentFrame") => {
                changes.frames.insert(target.to_string(), number(raw)?);
            }
            (false, "running") => {
                if !boolean(raw)? {
                    return None;
                }
                changes.running.push(target.to_string());
            }
            _ => return None,
        }
    }
    Some(())
}

/// Puts each state's timeline changes onto the timelines they name. Returns `None` if a
/// change does not fit the model, such as two animations of one timeline running in one
/// state.
pub(crate) fn apply_state_changes(
    timelines: &mut [Timeline],
    states: &[(StateId, StateChanges)],
) -> Option<()> {
    for (state, changes) in states {
        for timeline in timelines.iter_mut() {
            let running: Vec<&String> = changes
                .running
                .iter()
                .filter(|name| timeline.animations.iter().any(|a| &&a.name == name))
                .collect();
            let frame = changes.frames.get(&timeline.name);
            let binding = match (running.as_slice(), frame) {
                ([], None) => continue,
                ([name], None) => StateTimeline::Animation((*name).clone()),
                ([], Some(frame)) => StateTimeline::Frame(*frame),
                _ => return None,
            };
            timeline.states.push((*state, binding));
        }
        // Every name must belong to a timeline that was read.
        let known = |name: &String| {
            timelines
                .iter()
                .any(|t| t.name == *name || t.animations.iter().any(|a| a.name == *name))
        };
        if !changes.running.iter().all(known)
            || !changes.frames.keys().all(known)
            || !changes.enabled.iter().all(known)
        {
            return None;
        }
    }
    Some(())
}

/// Writes timeline objects.
pub(crate) struct TimelineWriter<'d> {
    pub doc: &'d SceneDocument,
    pub names: &'d HashMap<ItemId, String>,
}

impl TimelineWriter<'_> {
    fn line(out: &mut String, depth: usize, text: &str) {
        for _ in 0..depth {
            out.push_str(super::write::INDENT);
        }
        out.push_str(text);
        out.push('\n');
    }

    /// `Timeline { ... }` at `depth`, ending after the closing brace.
    pub fn timeline(&self, timeline: &Timeline, depth: usize, out: &mut String) {
        let doc = self.doc;
        let d = depth + 1;
        out.push_str("Timeline {\n");
        Self::line(out, d, &format!("id: {}", timeline.name));
        if !timeline.animations.is_empty() {
            Self::line(out, d, "animations: [");
            for (index, animation) in timeline.animations.iter().enumerate() {
                let e = d + 1;
                Self::line(out, e, "TimelineAnimation {");
                Self::line(out, e + 1, &format!("id: {}", animation.name));
                Self::line(out, e + 1, &format!("running: {}", animation.running));
                let loops = if animation.loops < 0 {
                    "Animation.Infinite".to_string()
                } else {
                    animation.loops.to_string()
                };
                Self::line(out, e + 1, &format!("loops: {loops}"));
                Self::line(out, e + 1, &format!("duration: {}", animation.duration));
                Self::line(out, e + 1, &format!("to: {}", format_number(animation.to)));
                Self::line(
                    out,
                    e + 1,
                    &format!("from: {}", format_number(animation.from)),
                );
                if animation.ping_pong {
                    Self::line(out, e + 1, "pingPong: true");
                }
                if let Some(state) = animation.finished_state.and_then(|s| doc.state(s)) {
                    let root = &self.names[&doc.root()];
                    Self::line(
                        out,
                        e + 1,
                        &format!("onFinished: {root}.state = {}", quote(&state.name)),
                    );
                }
                for _ in 0..e {
                    out.push_str(super::write::INDENT);
                }
                out.push('}');
                if index + 1 < timeline.animations.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            Self::line(out, d, "]");
        }
        Self::line(
            out,
            d,
            &format!("startFrame: {}", format_number(timeline.start_frame)),
        );
        Self::line(
            out,
            d,
            &format!("endFrame: {}", format_number(timeline.end_frame)),
        );
        Self::line(out, d, &format!("enabled: {}", timeline.enabled));
        if let Some(binding) = &timeline.frame_binding {
            let text = format!("currentFrame: {}", binding.source);
            let mut first = true;
            for l in text.split('\n') {
                if first {
                    Self::line(out, d, l);
                    first = false;
                } else if !l.is_empty() {
                    Self::line(out, d, l);
                }
            }
        }
        for group in &timeline.groups {
            let Some(item) = doc.item(group.target) else {
                continue;
            };
            out.push('\n');
            Self::line(out, d, "KeyframeGroup {");
            Self::line(out, d + 1, &format!("target: {}", self.names[&item.id]));
            Self::line(out, d + 1, &format!("property: {}", quote(&group.property)));
            for keyframe in &group.keyframes {
                Self::line(out, d + 1, "Keyframe {");
                match &keyframe.easing {
                    Easing::Type(name) if name == "Linear" => {}
                    Easing::Type(name) => {
                        Self::line(out, d + 2, &format!("easing.type: Easing.{name}"))
                    }
                    Easing::Bezier(points) => {
                        let points: Vec<String> =
                            points.iter().map(|p| format_number(*p)).collect();
                        Self::line(
                            out,
                            d + 2,
                            &format!("easing.bezierCurve: [{}]", points.join(", ")),
                        );
                    }
                }
                let value = format_value(&item.type_name, &keyframe.value, |id| {
                    self.names.get(&id).cloned()
                });
                Self::line(out, d + 2, &format!("value: {value}"));
                Self::line(
                    out,
                    d + 2,
                    &format!("frame: {}", format_number(keyframe.frame)),
                );
                Self::line(out, d + 1, "}");
            }
            Self::line(out, d, "}");
        }
        for _ in 0..depth {
            out.push_str(super::write::INDENT);
        }
        out.push('}');
    }

    /// The `PropertyChanges` that bind timelines to `state`, at `depth`.
    pub fn state_changes(&self, state: StateId, depth: usize, out: &mut String) {
        for timeline in self.doc.timelines() {
            let Some(binding) = timeline.state_binding(state) else {
                continue;
            };
            Self::line(out, depth, "PropertyChanges {");
            Self::line(out, depth + 1, &format!("target: {}", timeline.name));
            Self::line(out, depth + 1, "enabled: true");
            match binding {
                StateTimeline::Frame(frame) => {
                    Self::line(
                        out,
                        depth + 1,
                        &format!("currentFrame: {}", format_number(*frame)),
                    );
                    Self::line(out, depth, "}");
                }
                StateTimeline::Animation(name) => {
                    Self::line(out, depth, "}");
                    Self::line(out, depth, "PropertyChanges {");
                    Self::line(out, depth + 1, &format!("target: {name}"));
                    Self::line(out, depth + 1, "running: true");
                    Self::line(out, depth, "}");
                }
            }
        }
    }
}

/// Whether the items and states a read timeline names are still called what they were,
/// so its text still says the same thing.
pub(crate) fn names_unchanged(doc: &SceneDocument, timeline: &Timeline) -> bool {
    let targets_ok = timeline.groups.iter().all(|group| {
        doc.item(group.target)
            .is_some_and(|item| ItemId::from_qml_id(&item.name) == group.target)
    });
    let states_ok = timeline
        .animations
        .iter()
        .filter_map(|a| a.finished_state)
        .all(|id| {
            doc.state(id)
                .is_some_and(|state| StateId::from_qml_name(&state.name) == id)
        });
    let root_ok = timeline
        .animations
        .iter()
        .all(|a| a.finished_state.is_none())
        || doc
            .item(doc.root())
            .is_some_and(|root| ItemId::from_qml_id(&root.name) == doc.root());
    targets_ok && states_ok && root_ok
}

/// `header` with the timeline import added after its last import, if it lacks one.
pub(crate) fn with_import(header: &str) -> String {
    if header.contains("QtQuick.Timeline") {
        return header.to_string();
    }
    let mut lines: Vec<&str> = header.split('\n').collect();
    let at = lines
        .iter()
        .rposition(|line| line.trim_start().starts_with("import "))
        .map_or(0, |i| i + 1);
    lines.insert(at, IMPORT);
    lines.join("\n")
}
