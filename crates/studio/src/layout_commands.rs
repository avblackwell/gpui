//! Anchors and margins, and aligning and distributing the selection. The op builders read
//! a [`SceneDocument`] and return ops, so they are tested without a window; the wrappers
//! apply them to the [`Document`] as one undo step.

use gpui::{App, Entity};
use scene::{Evaluator, ItemId, Op, PropValue, Rect, SceneDocument, StateId};

use crate::document::Document;

/// An anchor line of an item, and the side of the anchored item that attaches to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
    Baseline,
}

impl Side {
    pub const ALL: [Side; 7] = [
        Side::Top,
        Side::Bottom,
        Side::Left,
        Side::Right,
        Side::HorizontalCenter,
        Side::VerticalCenter,
        Side::Baseline,
    ];

    /// The QML name, as in `anchors.horizontalCenter`.
    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::HorizontalCenter => "horizontalCenter",
            Side::Right => "right",
            Side::Top => "top",
            Side::VerticalCenter => "verticalCenter",
            Side::Bottom => "bottom",
            Side::Baseline => "baseline",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Side::Left => "Left",
            Side::HorizontalCenter => "H center",
            Side::Right => "Right",
            Side::Top => "Top",
            Side::VerticalCenter => "V center",
            Side::Bottom => "Bottom",
            Side::Baseline => "Baseline",
        }
    }

    fn from_name(name: &str) -> Option<Side> {
        Side::ALL.into_iter().find(|side| side.name() == name)
    }

    pub fn horizontal(self) -> bool {
        matches!(self, Side::Left | Side::HorizontalCenter | Side::Right)
    }

    /// The property that offsets this side from its line: a margin for edges, an offset for
    /// centers and the baseline.
    pub fn margin_name(self) -> String {
        match self {
            Side::HorizontalCenter | Side::VerticalCenter | Side::Baseline => {
                format!("anchors.{}Offset", self.name())
            }
            _ => format!("anchors.{}Margin", self.name()),
        }
    }

    /// The lines of a target this side can attach to.
    pub fn lines(self) -> &'static [Side] {
        if self.horizontal() {
            &[Side::Left, Side::HorizontalCenter, Side::Right]
        } else {
            &[
                Side::Top,
                Side::VerticalCenter,
                Side::Bottom,
                Side::Baseline,
            ]
        }
    }

    /// The line of `target` this side attaches to by default: the same line of the parent,
    /// and the facing edge of a sibling, so the item sits next to it.
    pub fn default_line(self, target: &str) -> Side {
        if target == "parent" {
            return self;
        }
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
            other => other,
        }
    }

    /// Sides that cannot be anchored together with this one.
    fn conflicts(self) -> &'static [Side] {
        match self {
            Side::Left | Side::Right => &[Side::HorizontalCenter],
            Side::HorizontalCenter => &[Side::Left, Side::Right],
            Side::Top | Side::Bottom => &[Side::VerticalCenter, Side::Baseline],
            Side::VerticalCenter => &[Side::Top, Side::Bottom, Side::Baseline],
            Side::Baseline => &[Side::Top, Side::Bottom, Side::VerticalCenter],
        }
    }
}

/// One side's anchor: the target (`parent` or a sibling's id) and its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub target: String,
    pub line: Side,
}

impl Anchor {
    pub fn new(target: impl Into<String>, line: Side) -> Self {
        Self {
            target: target.into(),
            line,
        }
    }

    fn parse(source: &str) -> Option<Anchor> {
        let (target, line) = source.trim().rsplit_once('.')?;
        Some(Anchor::new(target, Side::from_name(line)?))
    }

    fn source(&self) -> String {
        format!("{}.{}", self.target, self.line.name())
    }
}

/// An item's anchors as written in the file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchors {
    pub fill: Option<String>,
    pub center_in: Option<String>,
    sides: Vec<(Side, Anchor)>,
}

impl Anchors {
    pub fn read(doc: &SceneDocument, id: ItemId) -> Anchors {
        let binding = |name: &str| {
            doc.file_binding(id, &format!("anchors.{name}"))
                .map(|expr| expr.source.trim().to_string())
        };
        Anchors {
            fill: binding("fill"),
            center_in: binding("centerIn"),
            sides: Side::ALL
                .into_iter()
                .filter_map(|side| Some((side, Anchor::parse(&binding(side.name())?)?)))
                .collect(),
        }
    }

    pub fn side(&self, side: Side) -> Option<&Anchor> {
        self.sides.iter().find(|(s, _)| *s == side).map(|(_, a)| a)
    }

    pub fn is_empty(&self) -> bool {
        self.fill.is_none() && self.center_in.is_none() && self.sides.is_empty()
    }

    /// Whether anchors decide the item's width (`true`) or height.
    fn sizes(&self, horizontal: bool) -> bool {
        let (a, b) = if horizontal {
            (Side::Left, Side::Right)
        } else {
            (Side::Top, Side::Bottom)
        };
        self.fill.is_some() || (self.side(a).is_some() && self.side(b).is_some())
    }

    /// Whether anchors decide the item's position on an axis.
    pub fn positions(&self, horizontal: bool) -> bool {
        self.fill.is_some()
            || self.center_in.is_some()
            || self
                .sides
                .iter()
                .any(|(side, _)| side.horizontal() == horizontal)
    }
}

/// The shared margin, `anchors.margins`, if it is a number.
pub fn margins(doc: &SceneDocument, id: ItemId) -> Option<f64> {
    doc.file_binding(id, "anchors.margins")?
        .source
        .trim()
        .parse()
        .ok()
}

/// What `id` can anchor to: its parent, then its siblings by id.
pub fn targets(doc: &SceneDocument, id: ItemId) -> Vec<String> {
    let mut out = vec!["parent".to_string()];
    if let Some(parent) = doc.item(id).and_then(|item| item.parent) {
        let siblings = doc.item(parent).map_or(&[][..], |p| &p.children[..]);
        out.extend(
            siblings
                .iter()
                .filter(|s| **s != id)
                .filter_map(|s| doc.item(*s))
                .map(|s| s.name.clone()),
        );
    }
    out
}

/// Why `id` cannot be anchored, if it cannot: the root has no parent, and positioners and
/// layouts place their children themselves.
pub fn anchoring_blocked(doc: &SceneDocument, id: ItemId) -> Option<&'static str> {
    let parent = doc.item(id)?.parent;
    match parent {
        None => Some("The root item cannot be anchored."),
        Some(parent) if Evaluator::new(doc, None).arranges_children(parent) => {
            Some("Its parent positions it, so anchors have no effect.")
        }
        Some(_) => None,
    }
}

fn round(value: f64) -> f64 {
    (value * 100.).round() / 100.
}

fn number(value: f64) -> String {
    let value = round(value);
    if value.fract() == 0. {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn set(id: ItemId, name: impl Into<String>, value: Option<String>) -> Op {
    Op::SetFileBinding {
        id,
        name: name.into(),
        value,
    }
}

/// Where `target`'s `line` is in the coordinates of `id`'s parent.
fn line_position(
    eval: &Evaluator,
    doc: &SceneDocument,
    id: ItemId,
    target: &str,
    line: Side,
) -> Option<f64> {
    let parent = doc.item(id)?.parent?;
    let rect = if target == "parent" {
        let size = eval.geometry(parent).size;
        Rect {
            origin: Default::default(),
            size,
        }
    } else {
        let target = doc.find_by_name(target)?.id;
        let mut rect = eval.scene_rect(target);
        if parent != doc.root() {
            let origin = eval.scene_rect(parent).origin;
            rect.origin.x -= origin.x;
            rect.origin.y -= origin.y;
        }
        rect
    };
    Some(edge(&rect, line))
}

fn edge(rect: &Rect, side: Side) -> f64 {
    let (x, y, w, h) = (rect.origin.x, rect.origin.y, rect.size.x, rect.size.y);
    match side {
        Side::Left => x,
        Side::HorizontalCenter => x + w / 2.,
        Side::Right => x + w,
        Side::Top | Side::Baseline => y,
        Side::VerticalCenter => y + h / 2.,
        Side::Bottom => y + h,
    }
}

/// Ops that remove every `anchors.*` binding of `id` except the shared margins.
fn clear_anchor_ops(doc: &SceneDocument, id: ItemId, keep_margins: bool) -> Vec<Op> {
    doc.file_bindings(id)
        .into_iter()
        .filter(|(name, _)| name.starts_with("anchors."))
        .filter(|(name, _)| {
            !(keep_margins && (name.ends_with("Margin") || name == "anchors.margins"))
        })
        .map(|(name, _)| set(id, name, None))
        .collect()
}

/// Anchors `side` of `id` to `anchor`, or removes that anchor with `None`. A new anchor
/// gets the margin that keeps the item where it is. `fill` and `centerIn` turn into the
/// sides they stand for first, and sides that conflict with `side` are removed.
pub fn anchor_ops(doc: &SceneDocument, id: ItemId, side: Side, anchor: Option<Anchor>) -> Vec<Op> {
    let anchors = Anchors::read(doc, id);
    let eval = Evaluator::new(doc, None);
    let mut ops = Vec::new();
    let mut sides: Vec<(Side, Anchor)> = anchors.sides.clone();
    if let Some(fill) = &anchors.fill {
        ops.push(set(id, "anchors.fill", None));
        for line in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            sides.push((line, Anchor::new(fill.clone(), line)));
        }
    }
    if let Some(center) = &anchors.center_in {
        ops.push(set(id, "anchors.centerIn", None));
        for line in [Side::HorizontalCenter, Side::VerticalCenter] {
            sides.push((line, Anchor::new(center.clone(), line)));
        }
    }
    // Rewrite the expanded sides, dropping conflicts and the side being set.
    let expanded = anchors.fill.is_some() || anchors.center_in.is_some();
    for (other, other_anchor) in &sides {
        let drop = *other == side || (anchor.is_some() && side.conflicts().contains(other));
        if drop {
            if !expanded || anchors.side(*other).is_some() {
                ops.push(set(id, format!("anchors.{}", other.name()), None));
            }
            if *other != side {
                ops.push(set(id, other.margin_name(), None));
            }
        } else if expanded && anchors.side(*other).is_none() {
            ops.push(set(
                id,
                format!("anchors.{}", other.name()),
                Some(other_anchor.source()),
            ));
        }
    }
    match anchor {
        Some(anchor) => {
            let rect = eval.geometry(id);
            let line = line_position(&eval, doc, id, &anchor.target, anchor.line);
            let here = edge(&rect, side);
            let offset = line.map(|line| match side {
                Side::Right | Side::Bottom => line - here,
                _ => here - line,
            });
            ops.push(set(
                id,
                format!("anchors.{}", side.name()),
                Some(anchor.source()),
            ));
            // An edge with the shared margin keeps it; otherwise the edge gets its own.
            let shared = margins(doc, id);
            let margin = offset.map(round).unwrap_or(0.);
            let is_center = !matches!(side, Side::Left | Side::Right | Side::Top | Side::Bottom);
            let value = if margin == 0. && (is_center || shared.is_none())
                || !is_center && shared == Some(margin)
            {
                None
            } else {
                Some(number(margin))
            };
            ops.push(set(id, side.margin_name(), value));
        }
        None => ops.push(set(id, side.margin_name(), None)),
    }
    dedupe(ops)
}

/// Keeps the last op for each binding name, in the order of first appearance.
fn dedupe(ops: Vec<Op>) -> Vec<Op> {
    let mut out: Vec<Op> = Vec::new();
    for op in ops {
        if let Op::SetFileBinding { name, .. } = &op {
            if let Some(ix) = out
                .iter()
                .position(|o| matches!(o, Op::SetFileBinding { name: other, .. } if other == name))
            {
                out[ix] = op;
                continue;
            }
        }
        out.push(op);
    }
    out
}

/// Fills `target` (`parent` or a sibling): every other anchor goes, margins stay.
pub fn fill_ops(doc: &SceneDocument, id: ItemId, target: &str) -> Vec<Op> {
    let mut ops = clear_anchor_ops(doc, id, true);
    ops.retain(|op| !matches!(op, Op::SetFileBinding { name, .. } if name == "anchors.fill"));
    ops.push(set(id, "anchors.fill", Some(target.to_string())));
    ops
}

/// Centers `id` in `target`: every other anchor and margin goes.
pub fn center_ops(doc: &SceneDocument, id: ItemId, target: &str) -> Vec<Op> {
    let mut ops = clear_anchor_ops(doc, id, false);
    ops.retain(|op| !matches!(op, Op::SetFileBinding { name, .. } if name == "anchors.centerIn"));
    ops.push(set(id, "anchors.centerIn", Some(target.to_string())));
    ops
}

/// Removes every anchor and margin of `id`, keeping it where anchors put it: its current
/// position and anchored sizes become its `x`, `y`, `width` and `height`.
pub fn reset_ops(doc: &SceneDocument, id: ItemId) -> Vec<Op> {
    let anchors = Anchors::read(doc, id);
    let rect = Evaluator::new(doc, None).geometry(id);
    let mut ops = clear_anchor_ops(doc, id, false);
    let mut bake = |prop: &str, value: f64, when: bool| {
        if when {
            ops.push(Op::SetProp {
                id,
                state: None,
                prop: prop.into(),
                value: Some(PropValue::Number(round(value))),
            });
        }
    };
    bake("x", rect.origin.x, anchors.positions(true));
    bake("y", rect.origin.y, anchors.positions(false));
    bake("width", rect.size.x, anchors.sizes(true));
    bake("height", rect.size.y, anchors.sizes(false));
    ops
}

/// Sets a side's margin or offset, or removes it with `None`.
pub fn margin_ops(id: ItemId, name: &str, value: Option<f64>) -> Vec<Op> {
    vec![set(id, name, value.map(number))]
}

/// Applies anchor ops as one undo step. Anchors are base-state bindings, so they apply
/// whatever state is being edited.
pub fn apply(
    document: &Entity<Document>,
    label: impl Into<String>,
    build: impl FnOnce(&SceneDocument) -> Vec<Op>,
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let ops = build(doc.scene());
        if ops.is_empty() {
            return;
        }
        let _ = doc.transact(label, None, cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        });
    });
}

// Align and distribute.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
}

impl Align {
    pub const ALL: [Align; 6] = [
        Align::Left,
        Align::HorizontalCenter,
        Align::Right,
        Align::Top,
        Align::VerticalCenter,
        Align::Bottom,
    ];

    fn side(self) -> Side {
        match self {
            Align::Left => Side::Left,
            Align::HorizontalCenter => Side::HorizontalCenter,
            Align::Right => Side::Right,
            Align::Top => Side::Top,
            Align::VerticalCenter => Side::VerticalCenter,
            Align::Bottom => Side::Bottom,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Align::Left => "Align left edges",
            Align::HorizontalCenter => "Align horizontal centers",
            Align::Right => "Align right edges",
            Align::Top => "Align top edges",
            Align::VerticalCenter => "Align vertical centers",
            Align::Bottom => "Align bottom edges",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Align::Left => "Left",
            Align::HorizontalCenter => "Center",
            Align::Right => "Right",
            Align::Top => "Top",
            Align::VerticalCenter => "Middle",
            Align::Bottom => "Bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Distribute {
    /// Evenly spaced edges or centers, from the first item to the last.
    Lines(Align),
    /// Equal gaps between items, horizontally (`true`) or vertically. With a spacing the
    /// items are laid out from the first one with that gap.
    Spacing {
        horizontal: bool,
        spacing: Option<f64>,
    },
}

/// What items line up with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignTo {
    /// The bounds of the selected items.
    Selection,
    /// The root item.
    Root,
    /// One item that stays put, such as the first selected.
    KeyObject(ItemId),
}

impl AlignTo {
    pub fn label(self) -> &'static str {
        match self {
            AlignTo::Selection => "Selection",
            AlignTo::Root => "Root",
            AlignTo::KeyObject(_) => "Key object",
        }
    }
}

/// The ops of an align or distribute, and how many items were left as they are because
/// anchors or a positioner place them.
#[derive(Debug, Default, PartialEq)]
pub struct Arranged {
    pub ops: Vec<Op>,
    pub skipped: usize,
}

/// Moves of `ids` by a scene-coordinate delta, as `x` or `y` edits in `state`.
fn moves(
    doc: &SceneDocument,
    eval: &Evaluator,
    state: Option<StateId>,
    moved: impl IntoIterator<Item = (ItemId, f64)>,
    horizontal: bool,
) -> Vec<Op> {
    let prop = if horizontal { "x" } else { "y" };
    moved
        .into_iter()
        .filter(|(_, delta)| delta.abs() > 1e-9)
        .filter_map(|(id, delta)| {
            let rect = eval.geometry(id);
            let now = if horizontal {
                rect.origin.x
            } else {
                rect.origin.y
            };
            doc.item(id)?;
            Some(Op::SetProp {
                id,
                state,
                prop: prop.into(),
                value: Some(PropValue::Number(round(now + delta))),
            })
        })
        .collect()
}

/// The items that can move on an axis, and how many cannot.
fn movable(
    doc: &SceneDocument,
    eval: &Evaluator,
    ids: &[ItemId],
    horizontal: bool,
) -> (Vec<ItemId>, usize) {
    let mut out = Vec::new();
    let mut skipped = 0;
    for &id in ids {
        let Some(item) = doc.item(id) else { continue };
        let placed = item
            .parent
            .is_none_or(|parent| eval.arranges_children(parent))
            || Anchors::read(doc, id).positions(horizontal);
        if placed {
            skipped += 1;
        } else {
            out.push(id);
        }
    }
    (out, skipped)
}

pub fn align_ops(
    doc: &SceneDocument,
    state: Option<StateId>,
    ids: &[ItemId],
    how: Align,
    to: AlignTo,
) -> Arranged {
    let eval = Evaluator::new(doc, state);
    let side = how.side();
    let horizontal = side.horizontal();
    let (items, skipped) = movable(doc, &eval, ids, horizontal);
    let rects: Vec<Rect> = ids.iter().map(|id| eval.scene_rect(*id)).collect();
    let line = match to {
        AlignTo::KeyObject(key) => edge(&eval.scene_rect(key), side),
        AlignTo::Root => edge(&eval.geometry(doc.root()), side),
        AlignTo::Selection => {
            let edges = rects.iter().map(|r| edge(r, side));
            match side {
                Side::Left | Side::Top => edges.fold(f64::INFINITY, f64::min),
                Side::Right | Side::Bottom => edges.fold(f64::NEG_INFINITY, f64::max),
                _ => {
                    let lo = rects
                        .iter()
                        .map(|r| edge(r, if horizontal { Side::Left } else { Side::Top }))
                        .fold(f64::INFINITY, f64::min);
                    let hi = rects
                        .iter()
                        .map(|r| {
                            edge(
                                r,
                                if horizontal {
                                    Side::Right
                                } else {
                                    Side::Bottom
                                },
                            )
                        })
                        .fold(f64::NEG_INFINITY, f64::max);
                    (lo + hi) / 2.
                }
            }
        }
    };
    let moved = items
        .into_iter()
        .filter(|id| AlignTo::KeyObject(*id) != to)
        .map(|id| (id, line - edge(&eval.scene_rect(id), side)));
    Arranged {
        ops: moves(doc, &eval, state, moved, horizontal),
        skipped,
    }
}

pub fn distribute_ops(
    doc: &SceneDocument,
    state: Option<StateId>,
    ids: &[ItemId],
    how: Distribute,
) -> Arranged {
    let eval = Evaluator::new(doc, state);
    let horizontal = match how {
        Distribute::Lines(align) => align.side().horizontal(),
        Distribute::Spacing { horizontal, .. } => horizontal,
    };
    let (items, skipped) = movable(doc, &eval, ids, horizontal);
    let start_side = if horizontal { Side::Left } else { Side::Top };
    let end_side = if horizontal {
        Side::Right
    } else {
        Side::Bottom
    };
    let mut placed: Vec<(ItemId, Rect)> =
        items.iter().map(|id| (*id, eval.scene_rect(*id))).collect();
    let key = match how {
        Distribute::Lines(align) => align.side(),
        Distribute::Spacing { .. } => start_side,
    };
    placed.sort_by(|a, b| edge(&a.1, key).total_cmp(&edge(&b.1, key)));
    let needed = match how {
        Distribute::Spacing {
            spacing: Some(_), ..
        } => 2,
        _ => 3,
    };
    if placed.len() < needed {
        return Arranged {
            ops: Vec::new(),
            skipped,
        };
    }
    let n = placed.len();
    let moved: Vec<(ItemId, f64)> = match how {
        Distribute::Lines(align) => {
            let side = align.side();
            let first = edge(&placed[0].1, side);
            let last = edge(&placed[n - 1].1, side);
            let step = (last - first) / (n - 1) as f64;
            placed
                .iter()
                .enumerate()
                .map(|(i, (id, rect))| (*id, first + step * i as f64 - edge(rect, side)))
                .collect()
        }
        Distribute::Spacing { spacing, .. } => {
            let length = |r: &Rect| edge(r, end_side) - edge(r, start_side);
            let gap = spacing.unwrap_or_else(|| {
                let span = edge(&placed[n - 1].1, end_side) - edge(&placed[0].1, start_side);
                let total: f64 = placed.iter().map(|(_, r)| length(r)).sum();
                (span - total) / (n - 1) as f64
            });
            let mut at = edge(&placed[0].1, start_side);
            placed
                .iter()
                .map(|(id, rect)| {
                    let delta = at - edge(rect, start_side);
                    at += length(rect) + gap;
                    (*id, delta)
                })
                .collect()
        }
    };
    Arranged {
        ops: moves(doc, &eval, state, moved, horizontal),
        skipped,
    }
}

/// Applies an align or distribute to the selection as one undo step, reporting items that
/// anchors or a positioner keep in place.
pub fn arrange_selection(
    document: &Entity<Document>,
    label: &str,
    build: impl FnOnce(&SceneDocument, Option<StateId>, &[ItemId]) -> Arranged,
    cx: &mut App,
) {
    document.update(cx, |doc, cx| {
        let ids: Vec<ItemId> = doc
            .selection()
            .read(cx)
            .items()
            .iter()
            .copied()
            .filter(|id| doc.scene().contains(*id))
            .collect();
        let arranged = build(doc.scene(), doc.active_state(), &ids);
        let edits: Vec<_> = arranged
            .ops
            .into_iter()
            .filter_map(|op| match op {
                Op::SetProp {
                    id, prop, value, ..
                } => Some((id, prop, value)),
                _ => None,
            })
            .collect();
        if !edits.is_empty() {
            let _ = doc.set_props(label, edits, cx);
        }
        if arranged.skipped > 0 {
            doc.report_error(
                format!(
                    "{} item{} kept in place: anchors or a positioner place {}",
                    arranged.skipped,
                    if arranged.skipped == 1 {
                        " was"
                    } else {
                        "s were"
                    },
                    if arranged.skipped == 1 { "it" } else { "them" },
                ),
                cx,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "import QtQuick
Rectangle {
    id: root
    width: 400
    height: 300
    Rectangle { id: a; x: 10; y: 20; width: 50; height: 40 }
    Rectangle { id: b; x: 100; y: 60; width: 30; height: 30 }
    Rectangle { id: c; x: 300; y: 5; width: 60; height: 10 }
}
";

    fn load(text: &str) -> SceneDocument {
        SceneDocument::from_qml(text).unwrap().document
    }

    fn id(doc: &SceneDocument, name: &str) -> ItemId {
        doc.find_by_name(name).unwrap().id
    }

    macro_rules! apply {
        ($doc:ident, $ops:expr $(,)?) => {{
            let ops = $ops;
            $doc.apply_all(ops).unwrap();
        }};
    }

    fn rect(doc: &SceneDocument, name: &str) -> (f64, f64, f64, f64) {
        let r = Evaluator::new(doc, None).scene_rect(id(doc, name));
        (r.origin.x, r.origin.y, r.size.x, r.size.y)
    }

    fn binding(doc: &SceneDocument, name: &str, prop: &str) -> Option<String> {
        doc.file_binding(id(doc, name), prop)
            .map(|e| e.source.clone())
    }

    #[test]
    fn anchoring_keeps_items_in_place() {
        let mut doc = load(FILE);
        let a = id(&doc, "a");
        let before = rect(&doc, "a");
        apply!(
            doc,
            anchor_ops(
                &doc,
                a,
                Side::Right,
                Some(Anchor::new("parent", Side::Right))
            )
        );
        apply!(
            doc,
            anchor_ops(&doc, a, Side::Top, Some(Anchor::new("b", Side::Bottom)))
        );
        assert_eq!(rect(&doc, "a"), before);
        assert_eq!(
            binding(&doc, "a", "anchors.right").as_deref(),
            Some("parent.right")
        );
        assert_eq!(
            binding(&doc, "a", "anchors.rightMargin").as_deref(),
            Some("340")
        );
        assert_eq!(
            binding(&doc, "a", "anchors.top").as_deref(),
            Some("b.bottom")
        );
        assert_eq!(
            binding(&doc, "a", "anchors.topMargin").as_deref(),
            Some("-70")
        );

        // Centering horizontally drops the right anchor and its margin.
        apply!(
            doc,
            anchor_ops(
                &doc,
                a,
                Side::HorizontalCenter,
                Some(Anchor::new("parent", Side::HorizontalCenter))
            ),
        );
        assert_eq!(binding(&doc, "a", "anchors.right"), None);
        assert_eq!(binding(&doc, "a", "anchors.rightMargin"), None);
        assert_eq!(
            binding(&doc, "a", "anchors.horizontalCenterOffset").as_deref(),
            Some("-165")
        );
        assert_eq!(rect(&doc, "a"), before);

        // Removing an anchor removes its margin.
        apply!(doc, anchor_ops(&doc, a, Side::Top, None));
        assert_eq!(binding(&doc, "a", "anchors.top"), None);
        assert_eq!(binding(&doc, "a", "anchors.topMargin"), None);
    }

    #[test]
    fn fill_center_and_reset() {
        let mut doc = load(FILE);
        let b = id(&doc, "b");
        apply!(doc, margin_ops(b, "anchors.margins", Some(8.)));
        apply!(doc, fill_ops(&doc, b, "parent"));
        assert_eq!(rect(&doc, "b"), (8., 8., 384., 284.));
        assert!(Anchors::read(&doc, b).fill.is_some());

        // Removing one side of a fill keeps the other three.
        apply!(doc, anchor_ops(&doc, b, Side::Bottom, None));
        let anchors = Anchors::read(&doc, b);
        assert_eq!(anchors.fill, None);
        assert_eq!(
            anchors.side(Side::Left),
            Some(&Anchor::new("parent", Side::Left))
        );
        assert_eq!(anchors.side(Side::Bottom), None);
        assert_eq!(rect(&doc, "b"), (8., 8., 384., 30.));

        // Reset bakes where the anchors put the item.
        apply!(doc, reset_ops(&doc, b));
        assert!(Anchors::read(&doc, b).is_empty());
        assert_eq!(binding(&doc, "b", "anchors.margins"), None);
        assert_eq!(rect(&doc, "b"), (8., 8., 384., 30.));

        apply!(doc, center_ops(&doc, b, "parent"));
        assert_eq!(rect(&doc, "b"), (8., 135., 384., 30.));
        let text = doc.to_qml();
        assert!(text.contains("anchors.centerIn: parent"), "{text}");
    }

    #[test]
    fn targets_and_blocked_items() {
        let doc = load(
            "import QtQuick\nItem {\n    id: root\n    Item { id: a }\n    Row { id: row; Item { id: cell } }\n}\n",
        );
        assert_eq!(targets(&doc, id(&doc, "a")), vec!["parent", "row"]);
        assert!(anchoring_blocked(&doc, doc.root()).is_some());
        assert!(anchoring_blocked(&doc, id(&doc, "cell")).is_some());
        assert!(anchoring_blocked(&doc, id(&doc, "a")).is_none());
    }

    #[test]
    fn align_to_selection_root_and_key() {
        let mut doc = load(FILE);
        let ids = [id(&doc, "a"), id(&doc, "b"), id(&doc, "c")];
        let arranged = align_ops(&doc, None, &ids, Align::Left, AlignTo::Selection);
        assert_eq!(arranged.skipped, 0);
        apply!(doc, arranged.ops);
        for name in ["a", "b", "c"] {
            assert_eq!(rect(&doc, name).0, 10.);
        }
        apply!(
            doc,
            align_ops(&doc, None, &ids, Align::Bottom, AlignTo::Root).ops
        );
        for name in ["a", "b", "c"] {
            let (_, y, _, h) = rect(&doc, name);
            assert_eq!(y + h, 300.);
        }
        apply!(
            doc,
            align_ops(
                &doc,
                None,
                &ids,
                Align::VerticalCenter,
                AlignTo::KeyObject(ids[1])
            )
            .ops,
        );
        assert_eq!(rect(&doc, "b").1, 270.);
        assert_eq!(rect(&doc, "a").1, 265.);
    }

    #[test]
    fn distribute_lines_and_spacing() {
        let mut doc = load(FILE);
        let ids = [id(&doc, "a"), id(&doc, "b"), id(&doc, "c")];
        apply!(
            doc,
            distribute_ops(&doc, None, &ids, Distribute::Lines(Align::Left)).ops,
        );
        assert_eq!(rect(&doc, "b").0, 155.);

        apply!(
            doc,
            distribute_ops(
                &doc,
                None,
                &ids,
                Distribute::Spacing {
                    horizontal: true,
                    spacing: None
                }
            )
            .ops,
        );
        // Span 10..360 holds 140 of items, so gaps are 105.
        assert_eq!(rect(&doc, "b").0, 165.);
        assert_eq!(rect(&doc, "c").0, 300.);

        apply!(
            doc,
            distribute_ops(
                &doc,
                None,
                &ids,
                Distribute::Spacing {
                    horizontal: true,
                    spacing: Some(5.)
                }
            )
            .ops,
        );
        assert_eq!(rect(&doc, "b").0, 65.);
        assert_eq!(rect(&doc, "c").0, 100.);
    }

    #[test]
    fn anchored_items_are_skipped() {
        let mut doc = load(FILE);
        let ids = [id(&doc, "a"), id(&doc, "b"), id(&doc, "c")];
        apply!(doc, fill_ops(&doc, ids[2], "parent"));
        let arranged = align_ops(&doc, None, &ids, Align::Right, AlignTo::Selection);
        assert_eq!(arranged.skipped, 1);
    }
}
