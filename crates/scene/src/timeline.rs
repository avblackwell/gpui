//! Timelines: keyframe animation of properties, like QtQuick.Timeline's
//! `Timeline { KeyframeGroup { Keyframe { ... } } }`.
//!
//! A timeline runs from a start frame to an end frame. Each keyframe group animates one
//! property of one item; between two keyframes the value is interpolated with the later
//! keyframe's easing. Timeline animations play a range of frames over a duration.

use crate::{Easing, Expr, ItemId, PropName, PropValue, Rect, Rgba, StateId, TimelineId, Vec2};

/// One value at one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub frame: f64,
    pub value: PropValue,
    /// How the value moves from the previous keyframe to this one.
    pub easing: Easing,
}

impl Keyframe {
    pub fn new(frame: f64, value: PropValue) -> Self {
        Self {
            frame,
            value,
            easing: Easing::default(),
        }
    }
}

/// The keyframes of one property of one item: a track in the Timeline view.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeGroup {
    /// May refer to a deleted item, which comes back on undo; such groups are not written.
    pub target: ItemId,
    pub property: PropName,
    /// Sorted by frame, at most one per frame.
    pub keyframes: Vec<Keyframe>,
}

impl KeyframeGroup {
    pub fn new(target: ItemId, property: impl Into<PropName>) -> Self {
        Self {
            target,
            property: property.into(),
            keyframes: Vec::new(),
        }
    }

    /// The value at `frame`: the first keyframe's before it, the last one's after it, and
    /// in between the two neighbours interpolated with the later one's easing. Values that
    /// cannot be interpolated, such as text, hold until the next keyframe.
    pub fn value_at(&self, frame: f64) -> Option<PropValue> {
        let first = self.keyframes.first()?;
        if frame <= first.frame {
            return Some(first.value.clone());
        }
        let next = self.keyframes.iter().position(|k| k.frame > frame);
        let Some(next) = next else {
            return Some(self.keyframes.last()?.value.clone());
        };
        let (a, b) = (&self.keyframes[next - 1], &self.keyframes[next]);
        let span = b.frame - a.frame;
        let t = if span > 0. {
            (frame - a.frame) / span
        } else {
            1.
        };
        let progress = b.easing.value_at(t);
        Some(interpolate(&a.value, &b.value, progress).unwrap_or_else(|| a.value.clone()))
    }

    /// The keyframe exactly at `frame`, if there is one.
    pub fn at(&self, frame: f64) -> Option<&Keyframe> {
        self.keyframes.iter().find(|k| same_frame(k.frame, frame))
    }

    /// Sets the value at `frame`, adding a keyframe there if there is none.
    pub fn set(&mut self, frame: f64, value: PropValue) {
        match self
            .keyframes
            .iter_mut()
            .find(|k| same_frame(k.frame, frame))
        {
            Some(keyframe) => keyframe.value = value,
            None => {
                self.keyframes.push(Keyframe::new(frame, value));
                self.sort();
            }
        }
    }

    /// Removes the keyframe at `frame`. Returns whether there was one.
    pub fn remove(&mut self, frame: f64) -> bool {
        let before = self.keyframes.len();
        self.keyframes.retain(|k| !same_frame(k.frame, frame));
        self.keyframes.len() != before
    }

    /// Sorts by frame and drops all but the last keyframe on any one frame.
    pub fn sort(&mut self) {
        self.keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        let mut out: Vec<Keyframe> = Vec::with_capacity(self.keyframes.len());
        for keyframe in self.keyframes.drain(..) {
            match out.last_mut() {
                Some(last) if same_frame(last.frame, keyframe.frame) => *last = keyframe,
                _ => out.push(keyframe),
            }
        }
        self.keyframes = out;
    }
}

/// Frames closer than this are the same frame.
pub fn same_frame(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// `a` towards `b` by `t` (usually `0..=1`, more for overshooting curves). `None` when
/// the values cannot be interpolated, such as two strings.
pub fn interpolate(a: &PropValue, b: &PropValue, t: f64) -> Option<PropValue> {
    let lerp = |a: f64, b: f64| a + (b - a) * t;
    let vec = |a: &Vec2, b: &Vec2| Vec2 {
        x: lerp(a.x, b.x),
        y: lerp(a.y, b.y),
    };
    Some(match (a, b) {
        (PropValue::Number(a), PropValue::Number(b)) => PropValue::Number(lerp(*a, *b)),
        (PropValue::Int(a), PropValue::Int(b)) => {
            PropValue::Int(lerp(*a as f64, *b as f64).round() as i64)
        }
        (PropValue::Color(a), PropValue::Color(b)) => {
            let c = |a: f32, b: f32| lerp(f64::from(a), f64::from(b)).clamp(0., 1.) as f32;
            PropValue::Color(Rgba {
                r: c(a.r, b.r),
                g: c(a.g, b.g),
                b: c(a.b, b.b),
                a: c(a.a, b.a),
            })
        }
        (PropValue::Point(a), PropValue::Point(b)) => PropValue::Point(vec(a, b)),
        (PropValue::Size(a), PropValue::Size(b)) => PropValue::Size(vec(a, b)),
        (PropValue::Rect(a), PropValue::Rect(b)) => PropValue::Rect(Rect {
            origin: vec(&a.origin, &b.origin),
            size: vec(&a.size, &b.size),
        }),
        _ => return None,
    })
}

/// Plays a range of a timeline's frames, like `TimelineAnimation`.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineAnimation {
    /// The QML id. It shares the namespace of item ids.
    pub name: String,
    pub from: f64,
    pub to: f64,
    /// Milliseconds.
    pub duration: u32,
    /// How many times it plays; `-1` is `Animation.Infinite`.
    pub loops: i32,
    /// Plays forwards, then backwards.
    pub ping_pong: bool,
    /// Runs when the app starts, in the base state.
    pub running: bool,
    /// The state the root switches to when the animation finishes.
    pub finished_state: Option<StateId>,
}

impl TimelineAnimation {
    pub fn new(name: impl Into<String>, from: f64, to: f64) -> Self {
        Self {
            name: name.into(),
            from,
            to,
            duration: 1000,
            loops: 1,
            ping_pong: false,
            running: false,
            finished_state: None,
        }
    }

    /// The frame shown `ms` milliseconds after the animation starts, and whether it has
    /// finished by then.
    pub fn frame_at(&self, ms: f64) -> (f64, bool) {
        let duration = f64::from(self.duration.max(1));
        let cycle = if self.ping_pong {
            2. * duration
        } else {
            duration
        };
        let finished = self.loops >= 0 && ms >= cycle * f64::from(self.loops.max(1));
        let ms = if finished {
            cycle * f64::from(self.loops.max(1))
        } else {
            ms.max(0.)
        };
        let mut local = ms % cycle;
        if finished {
            local = if self.ping_pong { 0. } else { duration };
        }
        let progress = if local <= duration {
            local / duration
        } else {
            2. - local / duration
        };
        (self.from + (self.to - self.from) * progress, finished)
    }
}

/// What a state does with a timeline when it is entered: the "bind to states" table.
#[derive(Clone, Debug, PartialEq)]
pub enum StateTimeline {
    /// Run the animation with this name.
    Animation(String),
    /// Hold this frame.
    Frame(f64),
}

/// A keyframe timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub id: TimelineId,
    /// The QML id. It shares the namespace of item ids.
    pub name: String,
    pub start_frame: f64,
    pub end_frame: f64,
    /// Whether the timeline drives its properties. A disabled timeline is ignored.
    pub enabled: bool,
    /// `currentFrame` as a binding, such as `slider.value`: the timeline follows it.
    pub frame_binding: Option<Expr>,
    pub animations: Vec<TimelineAnimation>,
    pub groups: Vec<KeyframeGroup>,
    /// What each state does with this timeline. States not listed leave it as it is.
    pub states: Vec<(StateId, StateTimeline)>,
}

impl Timeline {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: TimelineId::new(),
            name: name.into(),
            start_frame: 0.,
            end_frame: 1000.,
            enabled: true,
            frame_binding: None,
            animations: Vec::new(),
            groups: Vec::new(),
            states: Vec::new(),
        }
    }

    pub fn group(&self, target: ItemId, property: &str) -> Option<&KeyframeGroup> {
        self.groups
            .iter()
            .find(|g| g.target == target && g.property == property)
    }

    pub fn group_mut(&mut self, target: ItemId, property: &str) -> Option<&mut KeyframeGroup> {
        self.groups
            .iter_mut()
            .find(|g| g.target == target && g.property == property)
    }

    /// Sets the value at `frame`, adding a keyframe and its group as needed.
    pub fn set_keyframe(&mut self, target: ItemId, property: &str, frame: f64, value: PropValue) {
        if self.group(target, property).is_none() {
            self.groups.push(KeyframeGroup::new(target, property));
        }
        self.group_mut(target, property)
            .expect("added above")
            .set(frame, value);
    }

    /// Removes the keyframe at `frame`, and the group if it is left empty.
    pub fn remove_keyframe(&mut self, target: ItemId, property: &str, frame: f64) -> bool {
        let Some(group) = self.group_mut(target, property) else {
            return false;
        };
        let removed = group.remove(frame);
        self.groups.retain(|g| !g.keyframes.is_empty());
        removed
    }

    /// The animated value of `property` at `frame`, if this timeline animates it.
    pub fn value_at(&self, target: ItemId, property: &str, frame: f64) -> Option<PropValue> {
        self.group(target, property)?.value_at(frame)
    }

    /// The items this timeline animates.
    pub fn targets(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.groups.iter().map(|g| g.target)
    }

    /// Every QML id the timeline declares: its own and its animations'.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.animations.iter().map(|a| a.name.as_str()))
    }

    pub fn refers_to_state(&self, state: StateId) -> bool {
        self.animations
            .iter()
            .any(|a| a.finished_state == Some(state))
            || self.states.iter().any(|(s, _)| *s == state)
    }

    /// What `state` does with the timeline, if anything.
    pub fn state_binding(&self, state: StateId) -> Option<&StateTimeline> {
        self.states
            .iter()
            .find(|(s, _)| *s == state)
            .map(|(_, binding)| binding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_between_keyframes() {
        let id = ItemId::new();
        let mut timeline = Timeline::new("timeline");
        timeline.set_keyframe(id, "x", 0., PropValue::Number(0.));
        timeline.set_keyframe(id, "x", 100., PropValue::Number(200.));
        assert_eq!(timeline.value_at(id, "x", -5.), Some(PropValue::Number(0.)));
        assert_eq!(
            timeline.value_at(id, "x", 50.),
            Some(PropValue::Number(100.))
        );
        assert_eq!(
            timeline.value_at(id, "x", 500.),
            Some(PropValue::Number(200.))
        );
        assert_eq!(timeline.value_at(id, "y", 50.), None);

        timeline.group_mut(id, "x").unwrap().keyframes[1].easing = Easing::Type("InQuad".into());
        assert_eq!(
            timeline.value_at(id, "x", 50.),
            Some(PropValue::Number(50.))
        );

        timeline.set_keyframe(id, "text", 0., PropValue::String("a".into()));
        timeline.set_keyframe(id, "text", 10., PropValue::String("b".into()));
        assert_eq!(
            timeline.value_at(id, "text", 9.),
            Some(PropValue::String("a".into()))
        );
    }

    #[test]
    fn keyframes_stay_sorted_and_unique() {
        let id = ItemId::new();
        let mut timeline = Timeline::new("timeline");
        for frame in [50., 10., 30., 10.] {
            timeline.set_keyframe(id, "x", frame, PropValue::Number(frame));
        }
        let frames: Vec<f64> = timeline.groups[0]
            .keyframes
            .iter()
            .map(|k| k.frame)
            .collect();
        assert_eq!(frames, vec![10., 30., 50.]);
        assert!(timeline.remove_keyframe(id, "x", 30.));
        assert!(!timeline.remove_keyframe(id, "x", 30.));
        timeline.remove_keyframe(id, "x", 10.);
        timeline.remove_keyframe(id, "x", 50.);
        assert!(timeline.groups.is_empty(), "empty groups are dropped");
    }

    #[test]
    fn colors_interpolate() {
        let a = PropValue::Color(Rgba::rgb(0x000000));
        let b = PropValue::Color(Rgba::rgb(0xffffff));
        let PropValue::Color(mid) = interpolate(&a, &b, 0.5).unwrap() else {
            panic!()
        };
        assert!((mid.r - 0.5).abs() < 1e-6);
    }

    #[test]
    fn animation_frames() {
        let mut animation = TimelineAnimation::new("a", 0., 1000.);
        animation.duration = 2000;
        assert_eq!(animation.frame_at(1000.), (500., false));
        assert_eq!(animation.frame_at(5000.), (1000., true));
        animation.ping_pong = true;
        assert_eq!(animation.frame_at(3000.), (500., false));
        assert_eq!(animation.frame_at(4000.), (0., true));
        animation.loops = -1;
        assert_eq!(animation.frame_at(41000.), (500., false));
    }
}
