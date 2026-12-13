//! Animations as they run: a tree of property animations, pauses, actions and groups,
//! stepped by the clock. The runtime builds trees from animation objects in the file,
//! from `NumberAnimation on x { ... }`, from `Behavior`s and from state transitions.

use std::collections::{HashMap, HashSet};

use scene::{Easing, ItemId, Rgba, Value};

/// One node of an animation as it runs.
#[derive(Clone, Debug)]
pub(crate) enum Node {
    /// Moves properties from `from` (or where they are when it starts) to `to`.
    Prop {
        targets: Vec<(ItemId, String)>,
        from: Option<Value>,
        to: Option<Value>,
        duration: f64,
        easing: Easing,
    },
    Pause(f64),
    /// A `ScriptAction`: code to run in the scope of object `owner`.
    Script {
        owner: usize,
        source: String,
    },
    /// A `PropertyAction`: sets properties at once.
    Action {
        targets: Vec<(ItemId, String)>,
        value: Option<Value>,
    },
    Sequential(Vec<Node>),
    Parallel(Vec<Node>),
}

impl Node {
    pub fn duration(&self) -> f64 {
        match self {
            Node::Prop { duration, .. } => duration.max(0.),
            Node::Pause(duration) => duration.max(0.),
            Node::Script { .. } | Node::Action { .. } => 0.,
            Node::Sequential(children) => children.iter().map(Node::duration).sum(),
            Node::Parallel(children) => children.iter().map(Node::duration).fold(0., f64::max),
        }
    }

    /// Sets `from` and `to` on every property animation that moves `key` or has no
    /// targets yet (which then moves `key`).
    pub fn retarget(&mut self, key: &(ItemId, String), from: &Value, to: &Value) {
        match self {
            Node::Prop {
                targets,
                from: f,
                to: t,
                ..
            } => {
                if targets.is_empty() {
                    targets.push(key.clone());
                }
                if targets.contains(key) {
                    *f = Some(from.clone());
                    *t = Some(to.clone());
                }
            }
            Node::Action { targets, .. } if targets.is_empty() => targets.push(key.clone()),
            Node::Sequential(children) | Node::Parallel(children) => {
                for child in children {
                    child.retarget(key, from, to);
                }
            }
            _ => {}
        }
    }
}

/// Where an animation's values go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    /// Written to the properties, as an animation object does in Qt.
    Write,
    /// Shown over the properties until the animation ends: a transition's or a
    /// Behavior's in-between values.
    Over,
}

/// What a running animation reads and writes through.
pub(crate) trait Sink {
    fn current(&mut self, id: ItemId, prop: &str) -> Value;
    fn write(&mut self, layer: Layer, id: ItemId, prop: &str, value: Value);
    fn script(&mut self, owner: usize, source: &str);
}

/// An animation running.
pub(crate) struct Run {
    pub node: Node,
    /// The animation object, for its `running` and its signals.
    pub item: Option<ItemId>,
    /// For a Behavior or a transition, what it animates.
    pub keys: Vec<(ItemId, String)>,
    /// How many times it plays; -1 for ever.
    pub loops: i32,
    pub layer: Layer,
    pub elapsed: f64,
    loop_index: i32,
    /// Start values of the property animations begun, by node index.
    started: HashMap<usize, Vec<Value>>,
    done: HashSet<usize>,
    /// What it wrote over the properties, to take away when it ends.
    pub written: HashSet<(ItemId, String)>,
}

impl Run {
    pub fn new(node: Node, layer: Layer) -> Self {
        Self {
            node,
            item: None,
            keys: Vec::new(),
            loops: 1,
            layer,
            elapsed: 0.,
            loop_index: 0,
            started: HashMap::new(),
            done: HashSet::new(),
            written: HashSet::new(),
        }
    }

    /// Moves on by `ms` and writes the values for the time reached. Whether it ended.
    pub fn step(&mut self, ms: f64, sink: &mut dyn Sink) -> bool {
        self.elapsed += ms;
        loop {
            let total = self.node.duration();
            let t = self.elapsed.min(total);
            let node = std::mem::replace(&mut self.node, Node::Pause(0.));
            let mut index = 0;
            self.apply(&node, t, &mut index, sink);
            self.node = node;
            if self.elapsed < total {
                return false;
            }
            let more = self.loops < 0 || self.loop_index + 1 < self.loops;
            if !more || total <= 0. {
                return true;
            }
            self.loop_index += 1;
            self.elapsed -= total;
            self.started.clear();
            self.done.clear();
        }
    }

    fn apply(&mut self, node: &Node, t: f64, index: &mut usize, sink: &mut dyn Sink) {
        let me = *index;
        *index += 1;
        match node {
            Node::Prop {
                targets,
                from,
                to,
                duration,
                easing,
            } => {
                if t < 0. || self.done.contains(&me) {
                    return;
                }
                let Some(to) = to else { return };
                let starts = self
                    .started
                    .entry(me)
                    .or_insert_with(|| {
                        targets
                            .iter()
                            .map(|(id, prop)| {
                                from.clone().unwrap_or_else(|| sink.current(*id, prop))
                            })
                            .collect()
                    })
                    .clone();
                let progress = if *duration <= 0. {
                    1.
                } else {
                    (t / duration).clamp(0., 1.)
                };
                let eased = easing.value_at(progress);
                for ((id, prop), start) in targets.iter().zip(&starts) {
                    let value = interpolate(start, to, eased, progress >= 1.);
                    if self.layer == Layer::Over {
                        self.written.insert((*id, prop.clone()));
                    }
                    sink.write(self.layer, *id, prop, value);
                }
                if progress >= 1. {
                    self.done.insert(me);
                }
            }
            Node::Pause(_) => {}
            Node::Script { owner, source } => {
                if t >= 0. && self.done.insert(me) {
                    sink.script(*owner, source);
                }
            }
            Node::Action { targets, value } => {
                if t >= 0. && self.done.insert(me) {
                    if let Some(value) = value {
                        for (id, prop) in targets {
                            sink.write(Layer::Write, *id, prop, value.clone());
                        }
                    }
                }
            }
            Node::Sequential(children) => {
                let mut offset = 0.;
                for child in children {
                    self.apply(child, t - offset, index, sink);
                    offset += child.duration();
                }
            }
            Node::Parallel(children) => {
                for child in children {
                    self.apply(child, t, index, sink);
                }
            }
        }
    }
}

/// The value `eased` of the way from `a` to `b`: numbers and colors move smoothly,
/// anything else jumps at the end.
pub(crate) fn interpolate(a: &Value, b: &Value, eased: f64, end: bool) -> Value {
    if end {
        return b.clone();
    }
    if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
        if !matches!(a, Value::String(_)) && !matches!(b, Value::String(_)) {
            return Value::Number(x + (y - x) * eased);
        }
    }
    if let (Some(x), Some(y)) = (a.to_color(), b.to_color()) {
        let mix = |p: f32, q: f32| p + (q - p) * eased as f32;
        return Value::Color(Rgba {
            r: mix(x.r, y.r),
            g: mix(x.g, y.g),
            b: mix(x.b, y.b),
            a: mix(x.a, y.a),
        });
    }
    a.clone()
}

/// An easing from QML's `easing.type` value, such as `Easing.OutQuad`.
pub(crate) fn easing_of(value: &Value) -> Easing {
    match value {
        Value::Enum(name) | Value::String(name) => {
            Easing::Type(name.rsplit('.').next().unwrap_or(name).to_string())
        }
        _ => Easing::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Log(
        Vec<(ItemId, String, Value)>,
        HashMap<(ItemId, String), Value>,
    );

    impl Sink for Log {
        fn current(&mut self, id: ItemId, prop: &str) -> Value {
            self.1
                .get(&(id, prop.to_string()))
                .cloned()
                .unwrap_or(Value::Number(0.))
        }
        fn write(&mut self, _: Layer, id: ItemId, prop: &str, value: Value) {
            self.1.insert((id, prop.to_string()), value.clone());
            self.0.push((id, prop.to_string(), value));
        }
        fn script(&mut self, _: usize, _: &str) {}
    }

    #[test]
    fn sequences_play_in_turn_and_loop() {
        let id = ItemId::new();
        let prop = |to: f64, duration: f64| Node::Prop {
            targets: vec![(id, "x".into())],
            from: None,
            to: Some(Value::Number(to)),
            duration,
            easing: Easing::default(),
        };
        let mut run = Run::new(
            Node::Sequential(vec![prop(100., 100.), Node::Pause(50.), prop(0., 100.)]),
            Layer::Write,
        );
        run.loops = 2;
        let mut log = Log(Vec::new(), HashMap::new());
        let x = |log: &Log| log.1[&(id, "x".into())].clone();
        assert!(!run.step(50., &mut log));
        assert_eq!(x(&log), Value::Number(50.));
        assert!(!run.step(100., &mut log));
        assert_eq!(x(&log), Value::Number(100.));
        assert!(!run.step(50., &mut log));
        assert_eq!(x(&log), Value::Number(50.));
        // The first loop ends at 250 ms and the second starts.
        assert!(!run.step(50., &mut log));
        assert_eq!(x(&log), Value::Number(0.));
        assert!(!run.step(50., &mut log));
        assert_eq!(x(&log), Value::Number(50.));
        assert!(run.step(200., &mut log));
        assert_eq!(x(&log), Value::Number(0.));
    }

    #[test]
    fn colors_blend() {
        let mid = interpolate(
            &Value::Color(Rgba::rgb(0x000000)),
            &Value::String("#ffffff".into()),
            0.5,
            false,
        );
        assert_eq!(mid.to_color().map(|c| c.r), Some(0.5));
    }
}
