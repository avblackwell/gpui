//! Undo and redo, and gestures that span many input events.

use std::time::{Duration, Instant};

use crate::op::{Applied, Changes, Op, OpError};
use crate::{ItemId, PropName, SceneDocument, StateId};

/// Consecutive edits of the same property within this window merge into one undo step,
/// so typing or nudging a value is undone in one go.
pub const COALESCE_WINDOW: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
struct CoalesceKey {
    id: ItemId,
    state: Option<StateId>,
    prop: PropName,
}

impl CoalesceKey {
    fn for_ops(ops: &[Op]) -> Option<Self> {
        match ops {
            [Op::SetProp {
                id, state, prop, ..
            }] => Some(Self {
                id: *id,
                state: *state,
                prop: prop.clone(),
            }),
            _ => None,
        }
    }
}

/// One undo step. `M` is editor metadata saved with it, such as the selection, so undo
/// can restore what was selected.
#[derive(Clone, Debug)]
struct Entry<M> {
    /// Names the document content right after this step. A step that changes (by
    /// coalescing) gets a fresh id, so a save point never names content it did not see.
    id: u64,
    label: String,
    ops: Vec<Op>,
    inverses: Vec<Op>,
    before: M,
    after: M,
    coalesce: Option<CoalesceKey>,
    at: Instant,
}

/// What an undo or redo did.
#[derive(Clone, Debug)]
pub struct Restored<M> {
    pub label: String,
    /// The metadata to restore: what was saved before the edit for undo, after it for redo.
    pub meta: M,
    pub changes: Changes,
}

/// A point in the history: which document content undo and redo have reached. Compare
/// positions to tell whether the document matches what was saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position(u64);

/// The undo and redo stacks, and the position that was last saved.
#[derive(Clone, Debug)]
pub struct History<M> {
    undo: Vec<Entry<M>>,
    redo: Vec<Entry<M>>,
    limit: usize,
    next_id: u64,
    /// The position of an empty undo stack. Starts at 0; when the oldest step is dropped
    /// to stay within the limit, it becomes that step's id, since undoing everything now
    /// stops at the content right after it.
    base: u64,
    saved: Position,
}

impl<M: Clone> Default for History<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Clone> History<M> {
    pub fn new() -> Self {
        Self::with_limit(1000)
    }

    /// Keeps at most `limit` undo steps, dropping the oldest.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
            next_id: 1,
            base: 0,
            saved: Position(0),
        }
    }

    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Where undo and redo stand now.
    pub fn position(&self) -> Position {
        Position(self.undo.last().map_or(self.base, |entry| entry.id))
    }

    /// Records that the document was saved as it is now.
    pub fn mark_saved(&mut self) {
        self.saved = self.position();
    }

    /// Records that the document was saved as it was at `position`. For saves that write
    /// in the background: edits made while writing leave the document dirty.
    pub fn mark_saved_at(&mut self, position: Position) {
        self.saved = position;
    }

    /// Whether the document differs from what was last saved. Undoing back to the saved
    /// content makes it clean again; so does redoing forward to it.
    pub fn is_dirty(&self) -> bool {
        self.position() != self.saved
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|entry| entry.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|entry| entry.label.as_str())
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Drops every step. The document stays dirty if it was.
    pub fn clear(&mut self) {
        let dirty = self.is_dirty();
        self.undo.clear();
        self.redo.clear();
        self.base = self.fresh_id();
        if !dirty {
            self.saved = self.position();
        }
    }

    /// Records an edit that was already applied to `doc`, clears redo and bumps the
    /// document's revision. Does nothing for an empty edit.
    ///
    /// With `coalesce`, a single-property edit merges into the previous step when that
    /// step set the same property less than [`COALESCE_WINDOW`] before `now`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        doc: &mut SceneDocument,
        label: impl Into<String>,
        applied: Applied,
        before: M,
        after: M,
        coalesce: bool,
        now: Instant,
    ) {
        if applied.is_empty() {
            return;
        }
        doc.bump_revision();
        self.redo.clear();
        let key = if coalesce {
            CoalesceKey::for_ops(&applied.ops)
        } else {
            None
        };
        let id = self.fresh_id();
        let saved = self.saved;
        if let (Some(key), Some(last)) = (&key, self.undo.last_mut()) {
            // Never merge into the step that was saved, so undo can get back to it.
            if last.coalesce.as_ref() == Some(key)
                && now.duration_since(last.at) <= COALESCE_WINDOW
                && Position(last.id) != saved
            {
                last.id = id;
                last.ops.extend(applied.ops);
                last.inverses.extend(applied.inverses);
                last.after = after;
                last.at = now;
                return;
            }
        }
        self.undo.push(Entry {
            id,
            label: label.into(),
            ops: applied.ops,
            inverses: applied.inverses,
            before,
            after,
            coalesce: key,
            at: now,
        });
        if self.undo.len() > self.limit {
            let dropped = self.undo.remove(0);
            self.base = dropped.id;
        }
    }

    /// Undoes the last step. On error (which means the document was changed outside the
    /// history) the step is dropped and the document is left as it was.
    pub fn undo(&mut self, doc: &mut SceneDocument) -> Result<Option<Restored<M>>, OpError> {
        let Some(mut entry) = self.undo.pop() else {
            return Ok(None);
        };
        let applied = doc.apply_all(entry.inverses.iter().rev().cloned())?;
        doc.bump_revision();
        // Applying the inverses yields the forward ops again; keep the fresh ones.
        entry.ops = applied.inverses.into_iter().rev().collect();
        entry.coalesce = None;
        let restored = Restored {
            label: entry.label.clone(),
            meta: entry.before.clone(),
            changes: applied.changes,
        };
        self.redo.push(entry);
        Ok(Some(restored))
    }

    /// Redoes the last undone step.
    pub fn redo(&mut self, doc: &mut SceneDocument) -> Result<Option<Restored<M>>, OpError> {
        let Some(mut entry) = self.redo.pop() else {
            return Ok(None);
        };
        let applied = doc.apply_all(entry.ops.iter().cloned())?;
        doc.bump_revision();
        entry.inverses = applied.inverses;
        let restored = Restored {
            label: entry.label.clone(),
            meta: entry.after.clone(),
            changes: applied.changes,
        };
        self.undo.push(entry);
        Ok(Some(restored))
    }
}

/// An edit that spans many input events, such as a drag or a slider scrub.
///
/// Each [`Gesture::preview`] replaces the previous preview, so the document always shows
/// the start state plus the latest ops. [`Gesture::commit`] records one undo step;
/// [`Gesture::cancel`] puts the document back.
#[derive(Debug)]
pub struct Gesture<M> {
    label: String,
    before: M,
    current: Applied,
}

impl<M: Clone> Gesture<M> {
    pub fn begin(label: impl Into<String>, before: M) -> Self {
        Self {
            label: label.into(),
            before,
            current: Applied::default(),
        }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// Reverts the previous preview and applies `ops` in its place. On error the previous
    /// preview stays applied.
    pub fn preview(
        &mut self,
        doc: &mut SceneDocument,
        ops: impl IntoIterator<Item = Op>,
    ) -> Result<Changes, OpError> {
        let previous = std::mem::take(&mut self.current);
        let previous_ops = previous.ops.clone();
        let mut changes = previous.revert(doc);
        match doc.apply_all(ops) {
            Ok(applied) => {
                changes.extend(applied.changes.clone());
                self.current = applied;
                Ok(changes)
            }
            Err(err) => {
                self.current = doc
                    .apply_all(previous_ops)
                    .expect("the previous preview applied to this state before");
                Err(err)
            }
        }
    }

    /// Puts the document back as it was when the gesture began.
    pub fn cancel(self, doc: &mut SceneDocument) -> Changes {
        self.current.revert(doc)
    }

    /// Records the gesture as one undo step. Returns `false` if it changed nothing.
    pub fn commit(
        self,
        history: &mut History<M>,
        doc: &mut SceneDocument,
        after: M,
        now: Instant,
    ) -> bool {
        if self.current.is_empty() {
            return false;
        }
        history.record(
            doc,
            self.label,
            self.current,
            self.before,
            after,
            false,
            now,
        );
        true
    }
}
