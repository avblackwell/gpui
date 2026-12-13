//! What moves with the clock in a running design: animation objects (started by their
//! `running` or `start()`), animations set on a property (`NumberAnimation on x`),
//! `Behavior`s, the transition between two states, and timeline animations.

use std::collections::HashMap;

use scene::placeholder::AnimationSpec;
use scene::{ItemId, PropValue, SceneDocument, StateId, StateTimeline, TimelineId, Value};
use serde_json::{json, Value as Json};

use crate::animate::{easing_of, Layer, Node, Run, Sink};
use crate::{quote, Runtime};

/// Why a run is running, which decides what ends or replaces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// An animation object in the file.
    Item,
    /// `NumberAnimation on x { ... }`.
    On,
    Behavior,
    Transition,
}

/// A timeline animation playing.
#[derive(Clone, Debug)]
struct TimelinePlay {
    animation: scene::TimelineAnimation,
    elapsed: f64,
}

#[derive(Default)]
pub(crate) struct Motion {
    runs: Vec<(Kind, Run)>,
    /// Animation objects that run by themselves (not inside a group or transition), and
    /// whether each was running at the last step.
    items: Vec<(ItemId, bool)>,
    /// Behaviors, by the property they watch: the object whose scope their code runs
    /// in, and the animation.
    behaviors: HashMap<(ItemId, String), (usize, AnimationSpec)>,
    has_transitions: bool,
    last_state: Option<StateId>,
    timeline: Option<TimelineId>,
    playing: Option<TimelinePlay>,
    /// Whether the timeline follows a binding, such as `currentFrame: slider.value`.
    timeline_bound: bool,
}

impl Motion {
    pub fn needs_clock(&self) -> bool {
        !self.runs.is_empty()
            || !self.items.is_empty()
            || !self.behaviors.is_empty()
            || self.has_transitions
            || self.playing.is_some()
            || self.timeline_bound
    }
}

/// A value as JSON, for writing it through the engine.
fn to_json(value: &Value) -> Option<Json> {
    Some(match value {
        Value::Number(n) => json!(n),
        Value::Bool(b) => json!(b),
        Value::String(s) | Value::Enum(s) => json!(s),
        Value::Color(c) => json!(c.to_hex()),
        _ => return None,
    })
}

fn to_prop(value: &Value) -> Option<PropValue> {
    Some(match value {
        Value::Number(n) => PropValue::Number(*n),
        Value::Bool(b) => PropValue::Bool(*b),
        Value::String(s) => PropValue::String(s.clone()),
        Value::Enum(s) => PropValue::Enum(s.clone()),
        Value::Color(c) => PropValue::Color(*c),
        Value::Item(id) => PropValue::ItemRef(*id),
        _ => return None,
    })
}

fn short(type_name: &str) -> &str {
    type_name.rsplit('.').next().unwrap_or(type_name)
}

fn loops_of(value: &Value) -> i32 {
    match value {
        Value::Number(n) if *n < 0. => -1,
        Value::Number(n) => (*n as i32).max(1),
        Value::Enum(name) | Value::String(name) if name.ends_with("Infinite") => -1,
        _ => 1,
    }
}

impl Sink for Runtime {
    fn current(&mut self, id: ItemId, prop: &str) -> Value {
        self.value(id, prop)
    }

    fn write(&mut self, layer: Layer, id: ItemId, prop: &str, value: Value) {
        match layer {
            Layer::Write => {
                if let Some(json) = to_json(&value) {
                    self.host.borrow_mut().capture = false;
                    self.input_quietly(id, prop, json);
                    self.host.borrow_mut().capture = true;
                }
            }
            Layer::Over => {
                if let Some(value) = to_prop(&value) {
                    let mut host = self.host.borrow_mut();
                    host.animated.insert((id, prop.to_string()), value);
                    host.changed();
                }
            }
        }
    }

    fn script(&mut self, owner: usize, source: &str) {
        self.call(&format!("__runIn({owner}, {});", quote(source)));
    }
}

impl Runtime {
    /// What `source` gives in the scope of object `i`.
    fn eval_in(&mut self, i: usize, source: &str) -> Value {
        let Some(text) = self
            .call(&format!("__evalIn({i}, {})", quote(source)))
            .and_then(|v| v.as_string().map(|s| s.to_std_string_escaped()))
        else {
            return Value::Undefined;
        };
        let Ok(json) = serde_json::from_str::<Json>(&text) else {
            return Value::Undefined;
        };
        if let Some(i) = json.get("i").and_then(Json::as_u64) {
            return self
                .host
                .borrow()
                .items
                .get(i as usize)
                .map_or(Value::Null, |id| Value::Item(*id));
        }
        match json.get("v") {
            Some(Json::Number(n)) => Value::Number(n.as_f64().unwrap_or(0.)),
            Some(Json::Bool(b)) => Value::Bool(*b),
            Some(Json::String(s)) => Value::String(s.clone()),
            _ => Value::Undefined,
        }
    }

    /// Finds what the design animates: animation objects, animations on properties,
    /// Behaviors, transitions and timelines, and starts what runs from the start.
    pub(crate) fn start_motion(&mut self, doc: &SceneDocument) {
        let items: Vec<ItemId> = self.host.borrow().items.clone();
        for (i, id) in items.iter().enumerate() {
            let Some(item) = doc.item(*id) else { continue };
            let name = short(&item.type_name);
            if scene::animation::is_animation(name) {
                let inside = item
                    .parent
                    .and_then(|p| doc.item(p))
                    .is_some_and(|p| scene::animation::is_animation(short(&p.type_name)));
                if !inside {
                    self.motion.items.push((*id, false));
                }
                continue;
            }
            for on in doc.item_script(*id).on_animations {
                let key = (*id, on.property.clone());
                if on.behavior {
                    self.host.borrow_mut().behaviors.insert(key.clone());
                    self.motion.behaviors.insert(key, (i, on.animation));
                } else {
                    let running = on.animation.property("running").map(|s| self.eval_in(i, s));
                    if running == Some(Value::Bool(false)) {
                        continue;
                    }
                    let loops = on
                        .animation
                        .property("loops")
                        .map_or(1, |s| loops_of(&self.eval_in(i, s)));
                    let node = self.spec_node(i, &on.animation, Some(&key));
                    let mut run = Run::new(node, Layer::Write);
                    run.loops = loops;
                    self.motion.runs.push((Kind::On, run));
                }
            }
        }
        self.motion.has_transitions = !doc.transitions().is_empty();
        let state = self.host.borrow().state;
        self.motion.last_state = state;
        if let Some(timeline) = doc.timelines().iter().find(|t| t.enabled) {
            self.motion.timeline = Some(timeline.id);
            self.motion.timeline_bound = timeline.frame_binding.is_some();
            let mut frame = timeline.start_frame;
            if state.is_none() {
                if let Some(animation) = timeline.animations.iter().find(|a| a.running) {
                    self.motion.playing = Some(TimelinePlay {
                        animation: animation.clone(),
                        elapsed: 0.,
                    });
                    frame = animation.from;
                }
            }
            self.host.borrow_mut().timeline = Some((timeline.id, frame));
            self.enter_timeline_state(doc, state);
            self.follow_timeline_binding();
        }
        self.step_motion(0.);
    }

    /// An animation object in the file as a tree, with `default` as its target when it
    /// names none (inside a Behavior or on a property).
    fn item_node(&mut self, id: ItemId, default: Option<&(ItemId, String)>) -> Option<Node> {
        let host = self.host.borrow();
        let doc = host.doc();
        drop(host);
        let item = doc.item(id)?;
        let declared = |rt: &Runtime, prop: &str| rt.declared(id, prop);
        let number = |rt: &Runtime, prop: &str, fallback: f64| {
            rt.value(id, prop).as_number().unwrap_or(fallback)
        };
        let targets = |rt: &Runtime| -> Vec<(ItemId, String)> {
            let mut objects: Vec<ItemId> = match rt.value(id, "target") {
                Value::Item(target) => vec![target],
                _ => Vec::new(),
            };
            if let Value::Array(list) = rt.value(id, "targets") {
                objects.extend(list.iter().filter_map(|v| match v {
                    Value::Item(target) => Some(*target),
                    _ => None,
                }));
            }
            let mut props: Vec<String> = ["property", "properties"]
                .iter()
                .filter(|p| rt.declared(id, p))
                .flat_map(|p| {
                    rt.value(id, p)
                        .to_text()
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                })
                .collect();
            if objects.is_empty() {
                objects.extend(default.map(|d| d.0));
            }
            if props.is_empty() {
                props.extend(default.map(|d| d.1.clone()));
            }
            objects
                .iter()
                .flat_map(|o| props.iter().map(move |p| (*o, p.clone())))
                .collect()
        };
        Some(match short(&item.type_name) {
            "PropertyAnimation" | "NumberAnimation" | "ColorAnimation" | "RotationAnimation" => {
                Node::Prop {
                    targets: targets(self),
                    from: declared(self, "from").then(|| self.value(id, "from")),
                    to: declared(self, "to").then(|| self.value(id, "to")),
                    duration: number(self, "duration", 250.),
                    easing: easing_of(&self.value(id, "easing.type")),
                }
            }
            "PauseAnimation" => Node::Pause(number(self, "duration", 250.)),
            "PropertyAction" => Node::Action {
                targets: targets(self),
                value: declared(self, "value").then(|| self.value(id, "value")),
            },
            "ScriptAction" => {
                let source = match item.props.get("script") {
                    Some(PropValue::Binding(expr)) => expr.source.clone(),
                    _ => doc
                        .file_binding(id, "script")
                        .map(|e| e.source.clone())
                        .unwrap_or_default(),
                };
                Node::Script {
                    owner: self.index(id)?,
                    source: crate::handler_body(&source),
                }
            }
            kind @ ("SequentialAnimation" | "ParallelAnimation") => {
                let children: Vec<Node> = item
                    .children
                    .clone()
                    .into_iter()
                    .filter_map(|child| self.item_node(child, default))
                    .collect();
                if kind == "SequentialAnimation" {
                    Node::Sequential(children)
                } else {
                    Node::Parallel(children)
                }
            }
            _ => return None,
        })
    }

    /// An animation written as text (inside a Behavior or on a property) as a tree, its
    /// values worked out in the scope of object `owner`.
    fn spec_node(
        &mut self,
        owner: usize,
        spec: &AnimationSpec,
        default: Option<&(ItemId, String)>,
    ) -> Node {
        let value =
            |rt: &mut Runtime, name: &str| spec.property(name).map(|s| rt.eval_in(owner, s));
        let duration = value(self, "duration")
            .and_then(|v| v.as_number())
            .unwrap_or(250.);
        let mut targets: Vec<(ItemId, String)> = Vec::new();
        let object = match value(self, "target") {
            Some(Value::Item(target)) => Some(target),
            _ => default.map(|d| d.0),
        };
        let props: Vec<String> = value(self, "property")
            .or_else(|| value(self, "properties"))
            .map(|v| {
                v.to_text()
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_else(|| default.map(|d| vec![d.1.clone()]).unwrap_or_default());
        if let Some(object) = object {
            targets.extend(props.iter().map(|p| (object, p.clone())));
        }
        match spec.type_name.as_str() {
            "PauseAnimation" => Node::Pause(duration),
            "ScriptAction" => Node::Script {
                owner,
                source: crate::handler_body(spec.property("script").unwrap_or("")),
            },
            "PropertyAction" => Node::Action {
                targets,
                value: value(self, "value"),
            },
            kind @ ("SequentialAnimation" | "ParallelAnimation") => {
                let children = spec
                    .children
                    .iter()
                    .map(|child| self.spec_node(owner, child, default))
                    .collect();
                if kind == "SequentialAnimation" {
                    Node::Sequential(children)
                } else {
                    Node::Parallel(children)
                }
            }
            _ => Node::Prop {
                targets,
                from: value(self, "from"),
                to: value(self, "to"),
                duration,
                easing: easing_of(&value(self, "easing.type").unwrap_or(Value::Undefined)),
            },
        }
    }

    /// Moves every animation on by `ms`, and starts and stops animation objects whose
    /// `running` changed.
    pub(crate) fn step_motion(&mut self, ms: f64) {
        // Animation objects started or stopped by `running` or their methods.
        let restarts: Vec<usize> = self
            .call("JSON.stringify(__restarts.splice(0, __restarts.length))")
            .and_then(|v| v.as_string().map(|s| s.to_std_string_escaped()))
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let items = self.motion.items.clone();
        let mut fresh = Vec::new();
        for (n, (id, was)) in items.iter().enumerate() {
            let running = self.value(*id, "running") == Value::Bool(true);
            let restarted = self.index(*id).is_some_and(|i| restarts.contains(&i));
            if running && (!was || restarted) {
                self.motion
                    .runs
                    .retain(|(kind, run)| !(*kind == Kind::Item && run.item == Some(*id)));
                if let Some(node) = self.item_node(*id, None) {
                    let mut run = Run::new(node, Layer::Write);
                    run.item = Some(*id);
                    run.loops = loops_of(&self.value(*id, "loops"));
                    fresh.push(run);
                    self.emit(*id, "started", &[]);
                }
            } else if !running && *was {
                let before = self.motion.runs.len();
                self.motion
                    .runs
                    .retain(|(kind, run)| !(*kind == Kind::Item && run.item == Some(*id)));
                if self.motion.runs.len() != before {
                    self.emit(*id, "stopped", &[]);
                }
            }
            self.motion.items[n].1 = running;
        }
        self.motion
            .runs
            .extend(fresh.into_iter().map(|run| (Kind::Item, run)));

        let mut runs = std::mem::take(&mut self.motion.runs);
        let mut ended = Vec::new();
        for (kind, run) in runs.iter_mut() {
            if run.step(ms, self) {
                ended.push((*kind, run.item, run.written.clone()));
            }
        }
        // Runs started while these stepped (a ScriptAction that changed state) stay.
        runs.retain(|(_, run)| run.elapsed < run.node.duration() || run.loops < 0);
        runs.append(&mut self.motion.runs);
        self.motion.runs = runs;
        for (kind, item, written) in ended {
            self.clear_over(&written);
            if kind == Kind::Item {
                if let Some(id) = item {
                    if let Some(entry) = self.motion.items.iter_mut().find(|(i, _)| *i == id) {
                        entry.1 = false;
                    }
                    self.input_quietly(id, "running", json!(false));
                    self.emit(id, "stopped", &[]);
                    self.emit(id, "finished", &[]);
                }
            }
        }
        self.step_timeline(ms);
    }

    /// Takes away the in-between values a run showed, so the properties show their own.
    fn clear_over(&mut self, written: &std::collections::HashSet<(ItemId, String)>) {
        if written.is_empty() {
            return;
        }
        let still: std::collections::HashSet<(ItemId, String)> = self
            .motion
            .runs
            .iter()
            .flat_map(|(_, run)| run.written.iter().cloned())
            .collect();
        let mut host = self.host.borrow_mut();
        for key in written {
            if !still.contains(key) {
                host.animated.remove(key);
            }
        }
        host.changed();
    }

    /// Starts what follows from a change: a transition when the state changed, and the
    /// Behaviors of properties code changed.
    pub(crate) fn after_change(&mut self) {
        let state = self.host.borrow().state;
        if state != self.motion.last_state {
            let old = self.motion.last_state;
            self.motion.last_state = state;
            self.begin_transition(old, state);
            let doc = self.host.borrow().doc();
            self.enter_timeline_state(doc, state);
        }
        let changes = std::mem::take(&mut self.host.borrow_mut().behavior_changes);
        for (key, shown) in changes {
            let Some((owner, spec)) = self.motion.behaviors.get(&key).cloned() else {
                continue;
            };
            // A Behavior already running on the property gives way, from where it is.
            let mut replaced = std::collections::HashSet::new();
            self.motion.runs.retain(|(kind, run)| {
                let same = *kind == Kind::Behavior && run.keys.contains(&key);
                if same {
                    replaced.extend(run.written.iter().cloned());
                }
                !same
            });
            {
                let mut host = self.host.borrow_mut();
                for k in &replaced {
                    host.animated.remove(k);
                }
                host.changed();
            }
            let to = self.value(key.0, &key.1);
            if to == shown {
                continue;
            }
            let mut node = self.spec_node(owner, &spec, Some(&key));
            node.retarget(&key, &shown, &to);
            let mut run = Run::new(node, Layer::Over);
            run.keys = vec![key];
            run.step(0., self);
            self.motion.runs.push((Kind::Behavior, run));
        }
    }

    /// Animates the change from state `old` to `new` with the transition that matches.
    fn begin_transition(&mut self, old: Option<StateId>, new: Option<StateId>) {
        let doc = self.host.borrow().doc();
        let Some(transition) = doc.transitions_in(None).find(|t| {
            (t.from.matches(old) && t.to.matches(new))
                || (t.reversible && t.from.matches(new) && t.to.matches(old))
        }) else {
            return;
        };
        // Where things are shown now, in-between values included, and where the new
        // state puts them.
        let (overrides, animated) = {
            let host = self.host.borrow();
            (host.overrides.clone(), host.animated.clone())
        };
        let mut before = scene::Evaluator::new(doc, old);
        for ((id, prop), value) in overrides.iter().chain(&animated) {
            before = before.with_override(*id, prop, value.clone());
        }
        let mut after = scene::Evaluator::new(doc, new);
        for ((id, prop), value) in &overrides {
            after = after.with_override(*id, prop, value.clone());
        }
        let changed: Vec<(ItemId, String)> = [old, new]
            .into_iter()
            .flatten()
            .flat_map(|s| doc.state_chain(Some(s)))
            .filter_map(|s| doc.state(s))
            .flat_map(|s| s.overrides.keys().cloned())
            .collect();
        let mut children = Vec::new();
        let mut keys = Vec::new();
        for animation in &transition.animations {
            let props: Vec<String> = animation
                .property
                .split(',')
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect();
            let targets: Vec<(ItemId, String)> = match animation.target {
                Some(target) => props.iter().map(|p| (target, p.clone())).collect(),
                None => changed
                    .iter()
                    .filter(|(_, p)| props.is_empty() || props.contains(p))
                    .cloned()
                    .collect(),
            };
            for key in targets {
                if keys.contains(&key) {
                    continue;
                }
                let from = before.value(key.0, &key.1);
                let to = after.value(key.0, &key.1);
                if from == to {
                    continue;
                }
                let prop = Node::Prop {
                    targets: vec![key.clone()],
                    from: Some(from),
                    to: Some(to),
                    duration: animation.duration as f64,
                    easing: animation.easing.clone(),
                };
                children.push(if animation.delay > 0 {
                    Node::Sequential(vec![Node::Pause(animation.delay as f64), prop])
                } else {
                    prop
                });
                keys.push(key);
            }
        }
        // A transition still running gives way to the new one.
        let mut replaced = std::collections::HashSet::new();
        self.motion.runs.retain(|(kind, run)| {
            if *kind == Kind::Transition {
                replaced.extend(run.written.iter().cloned());
            }
            *kind != Kind::Transition
        });
        {
            let mut host = self.host.borrow_mut();
            for key in &replaced {
                host.animated.remove(key);
            }
            host.changed();
        }
        if children.is_empty() {
            return;
        }
        let mut run = Run::new(Node::Parallel(children), Layer::Over);
        run.keys = keys;
        run.step(0., self);
        self.motion.runs.push((Kind::Transition, run));
    }

    /// What the timeline does on entering `state`: run one of its animations, or hold a
    /// frame.
    fn enter_timeline_state(&mut self, doc: &SceneDocument, state: Option<StateId>) {
        let Some(timeline) = self.motion.timeline.and_then(|t| doc.timeline(t)) else {
            return;
        };
        let Some(state) = state else { return };
        let Some((_, what)) = timeline.states.iter().find(|(s, _)| *s == state) else {
            return;
        };
        match what {
            StateTimeline::Animation(name) => {
                if let Some(animation) = timeline.animations.iter().find(|a| &a.name == name) {
                    self.motion.playing = Some(TimelinePlay {
                        animation: animation.clone(),
                        elapsed: 0.,
                    });
                    self.set_frame(animation.from);
                }
            }
            StateTimeline::Frame(frame) => {
                self.motion.playing = None;
                self.set_frame(*frame);
            }
        }
    }

    fn set_frame(&mut self, frame: f64) {
        let mut host = self.host.borrow_mut();
        if let Some((id, _)) = host.timeline {
            host.timeline = Some((id, frame));
            host.changed();
        }
    }

    /// A timeline whose `currentFrame` is bound follows the binding.
    fn follow_timeline_binding(&mut self) {
        if !self.motion.timeline_bound || self.motion.playing.is_some() {
            return;
        }
        let doc = self.host.borrow().doc();
        let Some(source) = self
            .motion
            .timeline
            .and_then(|t| doc.timeline(t))
            .and_then(|t| t.frame_binding.clone())
        else {
            return;
        };
        let frame = {
            let mut host = self.host.borrow_mut();
            host.eval().eval(doc.root(), &source.source).as_number()
        };
        if let Some(frame) = frame.filter(|f| f.is_finite()) {
            if self.host.borrow().timeline.map(|t| t.1) != Some(frame) {
                self.set_frame(frame);
            }
        }
    }

    fn step_timeline(&mut self, ms: f64) {
        let Some(play) = self.motion.playing.as_mut() else {
            self.follow_timeline_binding();
            return;
        };
        play.elapsed += ms;
        let animation = play.animation.clone();
        let duration = f64::from(animation.duration.max(1));
        let pass = (play.elapsed / duration).floor() as i64;
        let passes = if animation.ping_pong { 2 } else { 1 } * i64::from(animation.loops);
        let span = animation.to - animation.from;
        if animation.loops >= 0 && pass >= passes.max(1) {
            // Ends where its last pass ends.
            let backwards = animation.ping_pong && passes % 2 == 0;
            self.motion.playing = None;
            self.set_frame(if backwards {
                animation.from
            } else {
                animation.to
            });
            if let Some(state) = animation.finished_state {
                let doc = self.host.borrow().doc();
                let name = doc.state(state).map(|s| s.name.clone()).unwrap_or_default();
                self.host
                    .borrow_mut()
                    .set(0, "state", &json!({ "v": name }).to_string());
            }
            return;
        }
        let progress = (play.elapsed % duration) / duration;
        let forwards = !animation.ping_pong || pass % 2 == 0;
        let at = if forwards { progress } else { 1. - progress };
        self.set_frame(animation.from + span * at);
    }
}
