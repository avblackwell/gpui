//! The `Document` entity: the one scene document every panel reads and only these methods
//! write. It wraps the GPUI-free `scene` crate with change notification and the shared
//! selection, so undo restores what was selected. It also knows which file it came from
//! and whether it has changed since it was saved.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{Context, Entity, EventEmitter};
use scene::{
    Applied, Changes, Gesture, History, ItemId, Op, OpError, Position, PropValue, SceneDocument,
    StateId, TimelineId, Transaction,
};

use crate::selection::Selection;

/// Emitted once per committed transaction, undo, redo or gesture preview, after the
/// change is complete.
///
/// Panels re-render on `notify` without subscribing; they subscribe to this only for side
/// work such as rebuilding cached rows.
#[derive(Clone, Debug)]
pub enum DocEvent {
    Changed {
        touched: BTreeSet<ItemId>,
        structure_changed: bool,
    },
}

/// What undo entries store alongside the ops: the selection before and after.
type SelectionSnapshot = Vec<ItemId>;

/// An open file that is not the one being edited, with everything needed to go back to
/// it as it was: its undo history, editing context and selection.
struct Parked {
    scene: SceneDocument,
    history: History<SelectionSnapshot>,
    path: Option<PathBuf>,
    active_state: Option<StateId>,
    timeline: Option<TimelineId>,
    frame: f64,
    isolated: Option<Vec<ItemId>>,
    selection: Vec<ItemId>,
}

/// One of the open files, as the Open Documents view lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenFile {
    pub name: String,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub current: bool,
}

pub struct Document {
    scene: SceneDocument,
    history: History<SelectionSnapshot>,
    gesture: Option<Gesture<SelectionSnapshot>>,
    selection: Entity<Selection>,
    /// The state being edited. UI state, not document state: edits made while a state is
    /// active write overrides into it; in base (`None`) they write base values.
    active_state: Option<StateId>,
    /// The last edit that failed, for the status bar.
    last_error: Option<String>,
    /// The state group the States and Transitions views show: `None` for the root's own
    /// states, or a `StateGroup` item.
    state_group: Option<ItemId>,
    /// Every message shown in the status bar, counted, so the Output view can log each
    /// one even when the same text repeats.
    errors_reported: usize,
    /// What reading each file kept as text, by path, for the Issues view.
    load_warnings: HashMap<PathBuf, Vec<String>>,
    /// The file the document was opened from or last saved to. `None` until first saved.
    path: Option<PathBuf>,
    /// The timeline shown in the Timeline view and applied on the canvas, and the frame
    /// at its playhead. Editor state, not saved.
    timeline: Option<TimelineId>,
    frame: f64,
    /// Record mode: property edits in base write keyframes at the playhead.
    recording: bool,
    /// Isolate Selection: only these items (with their children and the items around
    /// them) show on the canvas. Editor state, not saved.
    isolated: Option<Vec<ItemId>>,
    /// The open files in order. The one being edited is `None` here; its content is in
    /// the fields above.
    open: Vec<Option<Parked>>,
    current: usize,
    /// Counts the times another file was put in place, for views that reset per file.
    file_serial: u64,
    /// Values bindings read by name, by where they come from (design tokens, the previewed
    /// translation), and all of them together.
    global_parts:
        std::collections::BTreeMap<&'static str, std::collections::HashMap<String, PropValue>>,
    globals: std::sync::Arc<std::collections::HashMap<String, PropValue>>,
    models: std::sync::Arc<std::collections::HashMap<String, Vec<scene::list_model::ListElement>>>,
    /// Outlines drawn around items on the canvas, such as translation test results. Editor
    /// state for the current file; cleared when another file is shown.
    marks: std::collections::HashMap<ItemId, scene::Rgba>,
    /// Go into Component steps, oldest first: the file each component was entered from,
    /// and the component's file. The canvas offers the way back while the last one is
    /// shown.
    trail: Vec<(PathBuf, PathBuf)>,
}

impl EventEmitter<DocEvent> for Document {}

/// The file name, or "Untitled" for a file never saved.
fn display_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .map_or_else(|| "Untitled".into(), |name| name.to_string_lossy().into())
}

impl Parked {
    /// A file as just opened: no history, base state, its first timeline.
    fn fresh(scene: SceneDocument, path: Option<PathBuf>) -> Self {
        let first = scene.timelines().first();
        Self {
            timeline: first.map(|t| t.id),
            frame: first.map_or(0., |t| t.start_frame),
            scene,
            history: History::new(),
            path,
            active_state: None,
            isolated: None,
            selection: Vec::new(),
        }
    }
}

impl Document {
    pub fn new(scene: SceneDocument, selection: Entity<Selection>) -> Self {
        Self {
            scene,
            history: History::new(),
            gesture: None,
            selection,
            active_state: None,
            last_error: None,
            state_group: None,
            errors_reported: 0,
            load_warnings: HashMap::new(),
            path: None,
            timeline: None,
            frame: 0.,
            recording: false,
            isolated: None,
            open: vec![None],
            current: 0,
            file_serial: 0,
            global_parts: Default::default(),
            globals: Default::default(),
            models: Default::default(),
            marks: Default::default(),
            trail: Vec::new(),
        }
        .with_first_timeline()
    }

    /// Shows the first timeline, at its start.
    fn with_first_timeline(mut self) -> Self {
        let first = self.scene.timelines().first();
        self.timeline = first.map(|t| t.id);
        self.frame = first.map_or(0., |t| t.start_frame);
        self.recording = false;
        self
    }

    /// The file the document was opened from or last saved to.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file name, or "Untitled" before the first save.
    pub fn display_name(&self) -> String {
        display_name(self.path.as_deref())
    }

    /// Whether the document has changed since it was opened or last saved. Undoing back to
    /// the saved content makes it clean again. Selection and the active state are not
    /// document content and never make it dirty.
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// The open files in order.
    pub fn open_files(&self) -> Vec<OpenFile> {
        self.open
            .iter()
            .enumerate()
            .map(|(index, parked)| match parked {
                Some(parked) => OpenFile {
                    name: display_name(parked.path.as_deref()),
                    path: parked.path.clone(),
                    dirty: parked.history.is_dirty(),
                    current: false,
                },
                None => OpenFile {
                    name: self.display_name(),
                    path: self.path.clone(),
                    dirty: self.is_dirty(),
                    current: index == self.current,
                },
            })
            .collect()
    }

    /// Sets the values from `source` that bindings read by name, such as design tokens,
    /// and redraws.
    pub fn set_globals(
        &mut self,
        source: &'static str,
        values: std::collections::HashMap<String, PropValue>,
        cx: &mut Context<Self>,
    ) {
        if self.global_parts.get(source) == Some(&values) {
            return;
        }
        self.global_parts.insert(source, values);
        let globals: std::sync::Arc<std::collections::HashMap<String, PropValue>> =
            std::sync::Arc::new(
                self.global_parts
                    .values()
                    .flat_map(|part| part.iter().map(|(k, v)| (k.clone(), v.clone())))
                    .collect(),
            );
        self.globals = globals.clone();
        self.scene.set_globals(globals);
        let touched = self.scene.items().map(|item| item.id).collect();
        self.emit_changed(
            Changes {
                touched,
                ..Default::default()
            },
            cx,
        );
    }

    /// Sets the list models from outside the file, such as placeholder data, and redraws.
    pub fn set_models(
        &mut self,
        models: std::sync::Arc<
            std::collections::HashMap<String, Vec<scene::list_model::ListElement>>,
        >,
        cx: &mut Context<Self>,
    ) {
        self.models = models.clone();
        self.scene.set_models(models);
        let touched = self.scene.items().map(|item| item.id).collect();
        self.emit_changed(
            Changes {
                touched,
                ..Default::default()
            },
            cx,
        );
    }

    /// Outlines items on the canvas in the given colors; an empty map clears them.
    pub fn set_marks(
        &mut self,
        marks: std::collections::HashMap<ItemId, scene::Rgba>,
        cx: &mut Context<Self>,
    ) {
        self.marks = marks;
        cx.notify();
    }

    pub fn marks(&self) -> &std::collections::HashMap<ItemId, scene::Rgba> {
        &self.marks
    }

    /// Changes whenever another file is put in place: opened, switched to or closed.
    pub fn file_serial(&self) -> u64 {
        self.file_serial
    }

    /// The index of the open file being edited.
    #[cfg(test)]
    pub fn current_index(&self) -> usize {
        self.current
    }

    /// The index of the open file saved at `path`, if any.
    pub fn find_open(&self, path: &Path) -> Option<usize> {
        let same = |p: &Path| {
            p == path
                || std::fs::canonicalize(p).ok().as_deref()
                    == std::fs::canonicalize(path).ok().as_deref()
                    && path.exists()
        };
        self.open_files()
            .iter()
            .position(|file| file.path.as_deref().is_some_and(same))
    }

    /// Opens `scene` as another open file and edits it. An untitled file nobody has
    /// changed is replaced instead, so the start-up scene does not linger.
    pub fn open_scene(
        &mut self,
        scene: SceneDocument,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.cancel_gesture(cx);
        let replace = self.path.is_none()
            && !self.is_dirty()
            && !self.history.can_undo()
            && !self.history.can_redo();
        let parked = Parked::fresh(scene, path);
        if replace {
            self.swap(parked, cx);
            return;
        }
        let old = self.swap(parked, cx);
        self.open[self.current] = Some(old);
        self.open.push(None);
        self.current = self.open.len() - 1;
        cx.notify();
    }

    /// Edits open file `index`, keeping the current one as it is.
    pub fn switch_to(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == self.current || index >= self.open.len() {
            return;
        }
        self.cancel_gesture(cx);
        let Some(next) = self.open[index].take() else {
            return;
        };
        let old = self.swap(next, cx);
        self.open[self.current] = Some(old);
        self.current = index;
        cx.notify();
    }

    /// Closes the current file without asking, and edits its neighbor. Closing the last
    /// file leaves a new untitled one.
    pub fn close_current(&mut self, blank: SceneDocument, cx: &mut Context<Self>) {
        self.cancel_gesture(cx);
        if self.open.len() == 1 {
            self.swap(Parked::fresh(blank, None), cx);
            return;
        }
        let index = self.current;
        let next_index = if index + 1 < self.open.len() {
            index + 1
        } else {
            index - 1
        };
        let next = self.open[next_index]
            .take()
            .expect("another file is parked");
        self.swap(next, cx);
        self.open.remove(index);
        self.current = if next_index > index {
            next_index - 1
        } else {
            next_index
        };
        self.open[self.current] = None;
        cx.notify();
    }

    /// Indices of the open files with unsaved changes.
    pub fn dirty_files(&self) -> Vec<usize> {
        self.open_files()
            .iter()
            .enumerate()
            .filter(|(_, file)| file.dirty)
            .map(|(index, _)| index)
            .collect()
    }

    /// Puts `parked` in place of the current file's content and returns the old content.
    fn swap(&mut self, parked: Parked, cx: &mut Context<Self>) -> Parked {
        let Parked {
            scene,
            history,
            path,
            active_state,
            timeline,
            frame,
            isolated,
            selection,
        } = parked;
        let mut touched: BTreeSet<ItemId> = self.scene.items().map(|item| item.id).collect();
        touched.extend(scene.items().map(|item| item.id));
        let old = Parked {
            scene: std::mem::replace(&mut self.scene, scene),
            history: std::mem::replace(&mut self.history, history),
            path: std::mem::replace(&mut self.path, path),
            active_state: std::mem::replace(&mut self.active_state, active_state),
            timeline: std::mem::replace(&mut self.timeline, timeline),
            frame: std::mem::replace(&mut self.frame, frame),
            isolated: std::mem::replace(&mut self.isolated, isolated),
            selection: self.selection.read(cx).items().to_vec(),
        };
        self.recording = false;
        self.last_error = None;
        self.state_group = None;
        self.file_serial += 1;
        self.marks.clear();
        self.scene.set_globals(self.globals.clone());
        self.scene.set_models(self.models.clone());
        self.selection.update(cx, |s, cx| s.set(selection, cx));
        self.emit_changed(
            Changes {
                touched,
                structure_changed: true,
                states_changed: true,
                transitions_changed: true,
                timelines_changed: true,
                imports_changed: true,
                logic_changed: true,
                annotations_changed: true,
            },
            cx,
        );
        old
    }

    /// The document as file text, and the history position it captures, for
    /// [`Document::mark_saved`] once the text is written. Ends any gesture first, so a
    /// half-finished drag is never saved.
    pub fn serialize(&mut self, cx: &mut Context<Self>) -> (String, Position) {
        self.cancel_gesture(cx);
        (self.scene.to_qml(), self.history.position())
    }

    /// Records that the text from [`Document::serialize`] at `position` was written to
    /// `path`. Edits made while it was being written leave the document dirty.
    pub fn mark_saved(&mut self, path: PathBuf, position: Position, cx: &mut Context<Self>) {
        self.history.mark_saved_at(position);
        // A saved component's instances in the other open files take its new values.
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string);
        if let (Some(name), Some(dir)) = (name, path.parent()) {
            if scene::components::is_component_name(&name) {
                let info = scene::components::component_type(&name, &self.scene);
                self.path = Some(path.clone());
                self.register_component(info, dir, cx);
            }
        }
        self.path = Some(path);
        self.last_error = None;
        cx.notify();
    }

    /// Makes component `info`, whose file is in `dir`, usable in every open file of that
    /// folder except its own.
    pub fn register_component(
        &mut self,
        info: scene::TypeInfo,
        dir: &Path,
        cx: &mut Context<Self>,
    ) {
        let own = scene::components::file_of(dir, info.name);
        let fits = |path: Option<&Path>| {
            path.is_some_and(|p| p.parent() == Some(dir) && p != own.as_path())
        };
        if fits(self.path.as_deref()) {
            self.scene.add_types([info.clone()]);
        }
        for parked in self.open.iter_mut().flatten() {
            if fits(parked.path.as_deref()) {
                parked.scene.add_types([info.clone()]);
            }
        }
        cx.notify();
    }

    /// Remembers that the component file `to` was entered from `from`, for the way back.
    pub fn push_trail(&mut self, from: PathBuf, to: PathBuf) {
        self.trail.retain(|(_, entered)| *entered != to);
        self.trail.push((from, to));
    }

    /// The file the shown component was entered from, while it is the last one entered.
    pub fn back_target(&self) -> Option<&Path> {
        let (from, to) = self.trail.last()?;
        (self.path.as_deref() == Some(to.as_path())).then_some(from.as_path())
    }

    /// Forgets the last Go into Component step, once it has been walked back.
    pub fn pop_trail(&mut self) {
        self.trail.pop();
    }

    pub fn scene(&self) -> &SceneDocument {
        &self.scene
    }

    /// Shows only `items` on the canvas (Isolate Selection), or everything with `None`.
    pub fn set_isolated(&mut self, items: Option<Vec<ItemId>>, cx: &mut Context<Self>) {
        self.isolated = items.filter(|items| !items.is_empty());
        cx.notify();
    }

    pub fn isolated(&self) -> Option<&[ItemId]> {
        self.isolated.as_deref()
    }

    /// Whether the item or one of its parents is locked in the Navigator.
    pub fn is_locked(&self, id: ItemId) -> bool {
        self.lineage(id).any(|item| item.editor.locked)
    }

    fn lineage(&self, id: ItemId) -> impl Iterator<Item = &scene::Item> {
        std::iter::successors(self.scene.item(id), |item| {
            item.parent.and_then(|p| self.scene.item(p))
        })
    }

    /// What the canvas leaves out: items hidden in the editor (with their children) or
    /// outside the isolated items, and items drawn bare because they only hold isolated
    /// items.
    pub fn canvas_filter(&self) -> (HashSet<ItemId>, HashSet<ItemId>) {
        let mut hidden = HashSet::new();
        let mut bare = HashSet::new();
        for item in self.scene.items() {
            if self.lineage(item.id).any(|i| i.editor.hidden) {
                hidden.insert(item.id);
            }
        }
        if let Some(isolated) = &self.isolated {
            for item in self.scene.items() {
                let inside = isolated
                    .iter()
                    .any(|i| self.scene.is_ancestor_or_self(*i, item.id));
                let around = isolated
                    .iter()
                    .any(|i| self.scene.is_ancestor_or_self(item.id, *i));
                if around && !inside {
                    bare.insert(item.id);
                } else if !inside {
                    hidden.insert(item.id);
                }
            }
        }
        (hidden, bare)
    }

    pub fn selection(&self) -> &Entity<Selection> {
        &self.selection
    }

    pub fn active_state(&self) -> Option<StateId> {
        self.active_state
    }

    /// The state group being edited: `None` for the root's own states.
    pub fn state_group(&self) -> Option<ItemId> {
        self.state_group
    }

    /// Shows `group`'s states and transitions, leaving a state of another group.
    pub fn set_state_group(&mut self, group: Option<ItemId>, cx: &mut Context<Self>) {
        if self.state_group == group {
            return;
        }
        self.state_group = group;
        let outside = self
            .active_state
            .and_then(|s| self.scene.state(s))
            .is_some_and(|s| s.group != group);
        if outside {
            self.set_active_state(None, cx);
        }
        // The States and Transitions views list another group now.
        self.emit_changed(
            Changes {
                states_changed: true,
                ..Default::default()
            },
            cx,
        );
    }

    pub fn set_active_state(&mut self, state: Option<StateId>, cx: &mut Context<Self>) {
        if self.active_state == state {
            return;
        }
        self.cancel_gesture(cx);
        self.active_state = state;
        // Every resolved value may differ in the new context.
        let touched = self.scene.items().map(|item| item.id).collect();
        self.emit_changed(
            Changes {
                touched,
                ..Default::default()
            },
            cx,
        );
    }

    /// The value shown for `prop` in the current editing context: the timeline's value at
    /// the playhead when the shown timeline animates it, else the state's or base value.
    pub fn resolve(&self, id: ItemId, prop: &str) -> Option<PropValue> {
        self.animated(id, prop)
            .or_else(|| self.scene.resolve(id, prop, self.active_state))
    }

    /// The shown timeline's value for `prop` at the playhead, if it animates it.
    pub fn animated(&self, id: ItemId, prop: &str) -> Option<PropValue> {
        let timeline = self.applied_timeline()?;
        self.scene.animated_value(timeline, self.frame, id, prop)
    }

    /// Whether the shown timeline animates `prop`, enabled or not.
    pub fn is_animated(&self, id: ItemId, prop: &str) -> bool {
        self.timeline
            .and_then(|t| self.scene.timeline(t))
            .is_some_and(|t| t.group(id, prop).is_some())
    }

    /// The timeline whose values show on the canvas: the shown one, if enabled. In a
    /// state, only when the state binds it to a frame; the frame is then the state's.
    fn applied_timeline(&self) -> Option<TimelineId> {
        let timeline = self.scene.timeline(self.timeline?)?;
        timeline.enabled.then_some(timeline.id)
    }

    // The Timeline view's state.

    /// The timeline shown in the Timeline view.
    pub fn timeline(&self) -> Option<TimelineId> {
        self.timeline
            .filter(|id| self.scene.timeline(*id).is_some())
    }

    pub fn set_timeline(&mut self, timeline: Option<TimelineId>, cx: &mut Context<Self>) {
        if self.timeline == timeline {
            return;
        }
        self.cancel_gesture(cx);
        self.timeline = timeline;
        if let Some(t) = timeline.and_then(|t| self.scene.timeline(t)) {
            self.frame = self
                .frame
                .clamp(t.start_frame, t.end_frame.max(t.start_frame));
        }
        self.emit_all_touched(cx);
    }

    /// The frame at the playhead.
    pub fn frame(&self) -> f64 {
        self.frame
    }

    /// Moves the playhead. Values on the canvas and in Properties follow.
    pub fn set_frame(&mut self, frame: f64, cx: &mut Context<Self>) {
        let frame = match self.timeline.and_then(|t| self.scene.timeline(t)) {
            Some(t) => frame.clamp(t.start_frame, t.end_frame.max(t.start_frame)),
            None => frame.max(0.),
        };
        if frame == self.frame {
            return;
        }
        self.frame = frame;
        let touched = self
            .timeline
            .and_then(|t| self.scene.timeline(t))
            .map(|t| t.targets().collect())
            .unwrap_or_default();
        self.emit_changed(
            Changes {
                touched,
                ..Default::default()
            },
            cx,
        );
    }

    pub fn recording(&self) -> bool {
        self.recording
    }

    pub fn set_recording(&mut self, recording: bool, cx: &mut Context<Self>) {
        self.recording = recording && self.timeline().is_some();
        cx.notify();
    }

    /// Whether an edit of `prop` should write a keyframe at the playhead rather than a
    /// value: in base, on an enabled timeline, while recording or when the property is
    /// already animated (its plain value would not show anyway).
    fn keyframes_edit(&self, id: ItemId, prop: &str) -> Option<TimelineId> {
        if self.active_state.is_some() {
            return None;
        }
        let timeline = self.applied_timeline()?;
        (self.recording || self.is_animated(id, prop)).then_some(timeline)
    }

    /// `ops` with property edits that [`Document::keyframes_edit`] covers turned into one
    /// edit of the timeline.
    fn route_keyframes(&self, ops: Vec<Op>) -> Vec<Op> {
        let mut timeline = None;
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            match &op {
                Op::SetProp {
                    id,
                    state: None,
                    prop,
                    value,
                } if self.keyframes_edit(*id, prop).is_some() => {
                    let tid = self.keyframes_edit(*id, prop).expect("checked");
                    let timeline = timeline.get_or_insert_with(|| {
                        self.scene
                            .timeline(tid)
                            .expect("applied timeline exists")
                            .clone()
                    });
                    match value {
                        Some(value) => timeline.set_keyframe(*id, prop, self.frame, value.clone()),
                        None => {
                            timeline.remove_keyframe(*id, prop, self.frame);
                        }
                    }
                }
                _ => out.push(op),
            }
        }
        out.extend(timeline.map(|timeline| Op::SetTimeline { timeline }));
        out
    }

    fn emit_all_touched(&mut self, cx: &mut Context<Self>) {
        let touched = self.scene.items().map(|item| item.id).collect();
        self.emit_changed(
            Changes {
                touched,
                ..Default::default()
            },
            cx,
        );
    }

    /// The state a value shown in the current editing context is inherited from, when the
    /// active state extends another state that sets it.
    pub fn inherited_from(&self, id: ItemId, prop: &str) -> Option<StateId> {
        self.scene.inherited_from(id, prop, self.active_state)
    }

    /// Whether `prop` is set in the current editing context rather than inherited.
    pub fn is_set(&self, id: ItemId, prop: &str) -> bool {
        self.scene.is_set(id, prop, self.active_state)
    }

    /// Shows an error in the status bar, such as a value that did not parse.
    pub fn report_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.last_error = Some(message.into());
        self.errors_reported += 1;
        cx.notify();
    }

    /// How many messages have been reported, to notice a new one.
    pub fn errors_reported(&self) -> usize {
        self.errors_reported
    }

    /// Notes from reading the open file: what was kept as text and cannot be edited.
    pub fn load_warnings(&self) -> &[String] {
        self.path
            .as_ref()
            .and_then(|p| self.load_warnings.get(p))
            .map_or(&[], Vec::as_slice)
    }

    pub fn set_load_warnings(&mut self, path: PathBuf, warnings: Vec<String>) {
        if warnings.is_empty() {
            self.load_warnings.remove(&path);
        } else {
            self.load_warnings.insert(path, warnings);
        }
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    /// Runs `f` as one undoable transaction. `f` applies ops through the transaction; if it
    /// fails, nothing is applied. On success, `select_after` (if given) becomes the
    /// selection, and undo will restore the selection from before.
    pub fn transact<R>(
        &mut self,
        label: impl Into<String>,
        select_after: Option<Vec<ItemId>>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Transaction) -> Result<R, OpError>,
    ) -> Result<R, OpError> {
        self.transact_inner(label.into(), select_after, false, cx, f)
    }

    fn transact_inner<R>(
        &mut self,
        label: String,
        select_after: Option<Vec<ItemId>>,
        coalesce: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Transaction) -> Result<R, OpError>,
    ) -> Result<R, OpError> {
        // A one-shot edit in the middle of a drag would interleave with its previews.
        self.cancel_gesture(cx);
        let before = self.selection.read(cx).items().to_vec();
        let (result, applied) = match self.scene.transaction(f) {
            Ok(ok) => ok,
            Err(err) => return Err(self.fail(err, cx)),
        };
        let after = select_after.unwrap_or_else(|| before.clone());
        let changes = applied.changes.clone();
        self.record(label, applied, before, after.clone(), coalesce);
        self.selection
            .update(cx, |selection, cx| selection.set(after, cx));
        self.emit_changed(changes, cx);
        Ok(result)
    }

    /// Sets (or with `None`, resets) a property in the current editing context. Repeated
    /// edits of the same property in quick succession are one undo step.
    pub fn set_prop(
        &mut self,
        id: ItemId,
        prop: &str,
        value: Option<PropValue>,
        cx: &mut Context<Self>,
    ) -> Result<(), OpError> {
        let state = self.active_state;
        let keyframe = self.keyframes_edit(id, prop).is_some();
        let label = match (&value, keyframe) {
            (Some(_), true) => format!("Set {prop} keyframe"),
            (None, true) => format!("Delete {prop} keyframe"),
            (Some(_), false) => format!("Set {prop}"),
            (None, false) => format!("Reset {prop}"),
        };
        let ops = self.route_keyframes(vec![Op::SetProp {
            id,
            state,
            prop: prop.to_string(),
            value,
        }]);
        self.transact_inner(label, None, true, cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        })
    }

    /// Sets (or resets) properties of several items in the current editing context as one
    /// undo step, writing keyframes where [`Document::set_prop`] would.
    pub fn set_props(
        &mut self,
        label: impl Into<String>,
        edits: Vec<(ItemId, String, Option<PropValue>)>,
        cx: &mut Context<Self>,
    ) -> Result<(), OpError> {
        let state = self.active_state;
        let ops = self.route_keyframes(
            edits
                .into_iter()
                .map(|(id, prop, value)| Op::SetProp {
                    id,
                    state,
                    prop,
                    value,
                })
                .collect(),
        );
        self.transact_inner(label.into(), None, false, cx, |tx| {
            ops.into_iter().try_for_each(|op| tx.apply(op))
        })
    }

    fn record(
        &mut self,
        label: String,
        applied: Applied,
        before: Vec<ItemId>,
        after: Vec<ItemId>,
        coalesce: bool,
    ) {
        self.last_error = None;
        self.history.record(
            &mut self.scene,
            label,
            applied,
            before,
            after,
            coalesce,
            Instant::now(),
        );
    }

    fn fail(&mut self, err: OpError, cx: &mut Context<Self>) -> OpError {
        self.last_error = Some(err.to_string());
        self.errors_reported += 1;
        cx.notify();
        err
    }

    // Gestures: edits that span many input events. A closure cannot stay open across
    // events, so these are separate calls.

    pub fn gesture_active(&self) -> bool {
        self.gesture.is_some()
    }

    /// Starts a gesture, cancelling any gesture already in progress.
    pub fn begin_gesture(&mut self, label: impl Into<String>, cx: &mut Context<Self>) {
        self.cancel_gesture(cx);
        let before = self.selection.read(cx).items().to_vec();
        self.gesture = Some(Gesture::begin(label, before));
    }

    /// Replaces the gesture's previous preview with `ops`. Applies them live and notifies,
    /// but records nothing.
    pub fn preview(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) -> Result<(), OpError> {
        if self.gesture.is_none() {
            return Ok(());
        }
        let ops = self.route_keyframes(ops);
        let gesture = self.gesture.as_mut().expect("checked above");
        match gesture.preview(&mut self.scene, ops) {
            Ok(changes) => {
                self.emit_changed(changes, cx);
                Ok(())
            }
            Err(err) => Err(self.fail(err, cx)),
        }
    }

    /// Ends the gesture, recording it as one undo step if it changed anything.
    pub fn commit_gesture(&mut self, cx: &mut Context<Self>) {
        let Some(gesture) = self.gesture.take() else {
            return;
        };
        let after = self.selection.read(cx).items().to_vec();
        if gesture.commit(&mut self.history, &mut self.scene, after, Instant::now()) {
            self.last_error = None;
            // The previews already notified; this updates the undo label in the UI.
            cx.notify();
        }
    }

    /// Ends the gesture and puts the document back as it was when it began.
    pub fn cancel_gesture(&mut self, cx: &mut Context<Self>) {
        if let Some(gesture) = self.gesture.take() {
            let changes = gesture.cancel(&mut self.scene);
            self.emit_changed(changes, cx);
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.cancel_gesture(cx);
        match self.history.undo(&mut self.scene) {
            Ok(Some(restored)) => self.restored(restored, cx),
            Ok(None) => {}
            Err(err) => {
                self.fail(err, cx);
            }
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.cancel_gesture(cx);
        match self.history.redo(&mut self.scene) {
            Ok(Some(restored)) => self.restored(restored, cx),
            Ok(None) => {}
            Err(err) => {
                self.fail(err, cx);
            }
        }
    }

    fn restored(&mut self, restored: scene::Restored<SelectionSnapshot>, cx: &mut Context<Self>) {
        self.last_error = None;
        self.selection
            .update(cx, |selection, cx| selection.set(restored.meta, cx));
        self.emit_changed(restored.changes, cx);
    }

    fn emit_changed(&mut self, changes: Changes, cx: &mut Context<Self>) {
        if changes.is_empty() {
            return;
        }
        if changes.states_changed
            && self
                .active_state
                .is_some_and(|state| self.scene.state(state).is_none())
        {
            self.active_state = None;
        }
        if changes.structure_changed && self.state_group.is_some_and(|g| !self.scene.contains(g)) {
            self.state_group = None;
        }
        if changes.timelines_changed && self.timeline().is_none() {
            let first = self.scene.timelines().first();
            self.timeline = first.map(|t| t.id);
            if self.timeline.is_none() {
                self.recording = false;
            }
        }
        if changes.structure_changed {
            let scene = &self.scene;
            self.selection.update(cx, |selection, cx| {
                selection.retain(|id| scene.contains(id), cx)
            });
        }
        cx.notify();
        cx.emit(DocEvent::Changed {
            touched: changes.touched,
            structure_changed: changes.structure_changed,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use scene::{sample, Item, Subtree};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup(cx: &mut TestAppContext) -> (Entity<Document>, Entity<Selection>) {
        let selection = cx.new(|_| Selection::default());
        let document = cx.new(|_| Document::new(sample::screen01(), selection.clone()));
        (document, selection)
    }

    fn id(document: &Entity<Document>, name: &str, cx: &mut TestAppContext) -> ItemId {
        document.read_with(cx, |doc, _| doc.scene().find_by_name(name).unwrap().id)
    }

    #[gpui::test]
    fn insert_then_undo_restores_items_and_selection(cx: &mut TestAppContext) {
        let (document, selection) = setup(cx);
        let start = document.read_with(cx, |doc, _| doc.scene().clone());
        let title = id(&document, "title", cx);
        selection.update(cx, |s, cx| s.select(title, cx));

        let events = Rc::new(RefCell::new(Vec::new()));
        let _sub = cx.update(|cx| {
            let events = events.clone();
            cx.subscribe(&document, move |_, event: &DocEvent, _| {
                events.borrow_mut().push(event.clone())
            })
        });

        let new_item = Item::new("Rectangle", "rectangle1");
        let new_id = new_item.id;
        document
            .update(cx, |doc, cx| {
                let root = doc.scene().root();
                doc.transact("Add Rectangle", Some(vec![new_id]), cx, |tx| {
                    tx.apply(Op::InsertItem {
                        subtree: Subtree::single(new_item),
                        parent: root,
                        index: 0,
                    })
                })
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            selection.read_with(cx, |s, _| s.items().to_vec()),
            vec![new_id]
        );
        assert!(matches!(
            events.borrow().as_slice(),
            [DocEvent::Changed { structure_changed: true, touched }] if touched.contains(&new_id)
        ));

        document.update(cx, |doc, cx| doc.undo(cx));
        assert_eq!(document.read_with(cx, |doc, _| doc.scene().clone()), start);
        assert_eq!(
            selection.read_with(cx, |s, _| s.items().to_vec()),
            vec![title]
        );

        document.update(cx, |doc, cx| doc.redo(cx));
        assert!(document.read_with(cx, |doc, _| doc.scene().contains(new_id)));
        assert_eq!(
            selection.read_with(cx, |s, _| s.items().to_vec()),
            vec![new_id]
        );
    }

    #[gpui::test]
    fn gesture_commits_one_step_and_cancel_reverts(cx: &mut TestAppContext) {
        let (document, _) = setup(cx);
        let logo = id(&document, "logo", cx);
        let x = |n: f64| Op::SetProp {
            id: logo,
            state: None,
            prop: "x".into(),
            value: Some(PropValue::Number(n)),
        };

        document.update(cx, |doc, cx| {
            doc.begin_gesture("Move", cx);
            for n in 0..10 {
                doc.preview(vec![x(n as f64)], cx).unwrap();
            }
            assert_eq!(doc.undo_label(), None, "previews record nothing");
            doc.commit_gesture(cx);
            assert_eq!(doc.undo_label(), Some("Move"));
            assert_eq!(doc.resolve(logo, "x"), Some(PropValue::Number(9.)));

            doc.begin_gesture("Move", cx);
            doc.preview(vec![x(50.)], cx).unwrap();
            doc.cancel_gesture(cx);
            assert_eq!(doc.resolve(logo, "x"), Some(PropValue::Number(9.)));

            doc.undo(cx);
            assert_eq!(doc.resolve(logo, "x"), Some(PropValue::Number(16.)));
        });
    }

    #[gpui::test]
    fn edits_in_a_state_write_overrides(cx: &mut TestAppContext) {
        let (document, _) = setup(cx);
        let title = id(&document, "title", cx);
        document.update(cx, |doc, cx| {
            let pressed = doc.scene().states()[0].id;
            doc.set_active_state(Some(pressed), cx);
            doc.set_prop(title, "x", Some(PropValue::Number(99.)), cx)
                .unwrap();
            assert_eq!(doc.resolve(title, "x"), Some(PropValue::Number(99.)));
            assert_eq!(
                doc.scene().resolve(title, "x", None),
                Some(PropValue::Number(52.))
            );

            // A failed edit changes nothing and is reported.
            assert!(doc
                .set_prop(title, "x", Some(PropValue::Bool(true)), cx)
                .is_err());
            assert!(doc.last_error().is_some());
        });
    }
}
