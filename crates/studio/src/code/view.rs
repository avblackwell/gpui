//! The Code view: the document as QML in an editor, kept in step with the design both
//! ways. Design edits rewrite the text while it has no edits of its own; typing in the
//! code is applied to the design a moment after it parses, as one undoable step. A syntax
//! error is marked where it is and leaves the design as it was.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use gpui::{
    actions, div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, KeyBinding,
    SharedString, Subscription, Task, Window,
};
use scene::{ItemId, LoadError, Op, SceneDocument};

use super::complete::Catalog;
use super::editor::{CodeEditor, CodeEditorEvent, Diagnostic};
use super::highlight::{self, Kind};
use super::preview::{self, LivePreview};
use super::ui_rules::{self, Issue};
use crate::actions::secondary;
use crate::document::{DocEvent, Document};
use crate::panels::small_button;
use crate::text_field::{TextField, TextFieldEvent};
use crate::theme;

actions!(
    code_view,
    [
        Find,
        FindReplace,
        FindNext,
        FindPrevious,
        CloseBar,
        Rename,
        ConfirmRename,
        Reformat,
        ToggleBreakpoint,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let view = Some("CodeView");
    cx.bind_keys([
        KeyBinding::new(secondary!("f"), Find, view),
        KeyBinding::new(secondary!("h"), FindReplace, view),
        KeyBinding::new("f3", FindNext, view),
        KeyBinding::new("shift-f3", FindPrevious, view),
        KeyBinding::new("f2", Rename, view),
        KeyBinding::new("f9", ToggleBreakpoint, view),
        KeyBinding::new(secondary!("shift-i"), Reformat, view),
        KeyBinding::new("escape", CloseBar, Some("CodeBar > TextField")),
        KeyBinding::new("enter", FindNext, Some("CodeFind > TextField")),
        KeyBinding::new("shift-enter", FindPrevious, Some("CodeFind > TextField")),
        KeyBinding::new("enter", ConfirmRename, Some("CodeRename > TextField")),
    ]);
}

/// How long typing pauses before the code is applied to the design.
const APPLY_DELAY: Duration = Duration::from_millis(450);
/// How long design edits settle before the text is rewritten, so a drag does not
/// rewrite it every frame.
const REFRESH_DELAY: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bar {
    None,
    Find,
    Replace,
    Rename,
}

pub struct CodeView {
    document: Entity<Document>,
    editor: Entity<CodeEditor>,
    find_field: Entity<TextField>,
    replace_field: Entity<TextField>,
    rename_field: Entity<TextField>,
    bar: Bar,
    /// The word being renamed.
    renaming: Option<String>,
    /// The text that matches the design. The editor has edits of its own while its text
    /// differs.
    synced: String,
    /// Items' object ranges in `synced`, worked out when first needed.
    ranges: Option<HashMap<ItemId, Range<usize>>>,
    /// An error that keeps the code from being applied.
    error: Option<String>,
    /// The design changed while the code had edits that could not be applied.
    conflict: bool,
    issues: Vec<Issue>,
    visible: bool,
    stale: bool,
    /// The next document change is our own edit and needs no rewrite.
    skip_change: bool,
    apply_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    preview: LivePreview,
    /// Live Preview's window, which runs the design with no Qt.
    player: crate::player_window::PlayerWindow,
    /// Where the preview's output goes.
    output: Option<crate::output::Sink>,
    preview_on: bool,
    debugger: Option<Entity<crate::debugger::Debugger>>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CodeView {
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = document.read(cx).scene().to_qml();
        let editor = cx.new(|cx| CodeEditor::new(text.clone(), cx));
        let field = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| {
                let mut field = TextField::new("", window, cx);
                field.set_placeholder(placeholder);
                field
            })
        };
        let find_field = field("Find", window, cx);
        let replace_field = field("Replace with", window, cx);
        let rename_field = field("New name", window, cx);
        let subscriptions = vec![
            cx.subscribe(&document, |this, _, _: &DocEvent, cx| {
                this.document_changed(cx)
            }),
            cx.subscribe(
                &editor,
                |this, _, event: &CodeEditorEvent, cx| match event {
                    CodeEditorEvent::Edited => this.edited(cx),
                    CodeEditorEvent::CursorMoved => this.select_item_at_cursor(cx),
                    CodeEditorEvent::ToggleBreakpoint(line) => this.toggle_breakpoint(*line, cx),
                },
            ),
            // Matches update as the query is typed.
            cx.observe(&find_field, |this, _, cx| this.update_matches(cx)),
            cx.subscribe(&rename_field, |this, _, event: &TextFieldEvent, cx| {
                let TextFieldEvent::Commit(_) = event;
                this.rename_field.update(cx, |field, cx| {
                    let text = field.text().to_string();
                    field.set_text(text, cx)
                });
            }),
        ];
        let mut this = Self {
            document,
            editor,
            find_field,
            replace_field,
            rename_field,
            bar: Bar::None,
            renaming: None,
            synced: text,
            ranges: None,
            error: None,
            conflict: false,
            issues: Vec::new(),
            visible: false,
            stale: false,
            skip_change: false,
            apply_task: None,
            refresh_task: None,
            preview: LivePreview::default(),
            player: Default::default(),
            output: None,
            preview_on: false,
            debugger: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.update_catalog(cx);
        this.check_rules(cx);
        this
    }

    /// Whether the code has edits the design does not have yet.
    pub fn has_unapplied_edits(&self, cx: &App) -> bool {
        self.editor.read(cx).text() != self.synced
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible && self.stale {
            self.refresh(cx);
        }
    }

    /// Applies pending code edits now, as before saving.
    pub fn commit_drafts(&mut self, cx: &mut Context<Self>) {
        if self.apply_task.take().is_some() {
            self.apply(cx);
        }
    }

    // Design to code.

    /// Uses `debugger` for breakpoints, and shows where it stops.
    pub fn set_debugger(
        &mut self,
        debugger: Entity<crate::debugger::Debugger>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(&debugger, |this, _, cx| this.sync_debugger(cx))
            .detach();
        self.debugger = Some(debugger);
        self.sync_debugger(cx);
    }

    /// Sets or clears the breakpoint on `line` (from 0) of the open file.
    pub fn toggle_breakpoint(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger.clone() else {
            return;
        };
        let path = self.document.read(cx).path().map(Path::to_path_buf);
        debugger.update(cx, |d, cx| d.toggle_breakpoint(path.as_deref(), line, cx));
    }

    #[cfg(test)]
    pub fn editor(&self) -> &Entity<CodeEditor> {
        &self.editor
    }

    /// The line (from 0) the cursor is on.
    pub fn cursor_line(&self, cx: &App) -> usize {
        let editor = self.editor.read(cx);
        editor.text()[..editor.cursor()].matches('\n').count()
    }

    fn sync_debugger(&mut self, cx: &mut Context<Self>) {
        let Some(debugger) = &self.debugger else {
            return;
        };
        let path = self.document.read(cx).path().map(Path::to_path_buf);
        let (breakpoints, exec_line) = {
            let debugger = debugger.read(cx);
            (
                debugger.breakpoints(path.as_deref()),
                debugger.paused_line(path.as_deref()),
            )
        };
        self.editor.update(cx, |editor, cx| {
            if editor.breakpoints != breakpoints || editor.exec_line != exec_line {
                editor.breakpoints = breakpoints;
                editor.exec_line = exec_line;
                cx.notify();
            }
        });
    }

    fn document_changed(&mut self, cx: &mut Context<Self>) {
        // Another file shows its own breakpoints.
        self.sync_debugger(cx);
        if std::mem::take(&mut self.skip_change) {
            return;
        }
        if !self.visible && !self.preview_on {
            self.stale = true;
            return;
        }
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            this.update(cx, |this, cx| this.refresh(cx)).ok();
        }));
    }

    /// Rewrites the text from the design, unless the code has edits of its own.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        self.refresh_task = None;
        let text = self.document.read(cx).scene().to_qml();
        if self.preview_on {
            self.update_preview(&text, cx);
        }
        if text == self.synced {
            return;
        }
        self.update_catalog(cx);
        if self.has_unapplied_edits(cx) {
            self.conflict = true;
            cx.notify();
            return;
        }
        self.editor.update(cx, |editor, cx| {
            editor.set_text(text.clone(), cx);
            editor.diagnostic = None;
        });
        self.synced = text;
        self.ranges = None;
        self.error = None;
        self.conflict = false;
        self.check_rules(cx);
        self.update_matches(cx);
        cx.notify();
    }

    /// Drops the code's own edits and shows the design's text.
    fn use_design(&mut self, cx: &mut Context<Self>) {
        self.apply_task = None;
        self.synced.clear();
        self.editor.update(cx, |editor, cx| editor.set_text("", cx));
        self.refresh(cx);
    }

    fn update_catalog(&mut self, cx: &mut Context<Self>) {
        let catalog = Catalog::new(self.document.read(cx).scene());
        self.editor
            .update(cx, |editor, _| editor.set_completer(catalog.completer()));
    }

    fn check_rules(&mut self, cx: &mut Context<Self>) {
        let ui_file = self
            .document
            .read(cx)
            .path()
            .is_some_and(ui_rules::is_ui_file);
        self.issues = if ui_file {
            ui_rules::check(self.editor.read(cx).text())
        } else {
            Vec::new()
        };
    }

    // Code to design.

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.ranges = None;
        self.update_matches(cx);
        self.apply_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APPLY_DELAY).await;
            this.update(cx, |this, cx| {
                this.apply_task = None;
                this.apply(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    /// Reads the code and, if it is valid, makes the design match it.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text().to_string();
        self.check_rules(cx);
        if text == self.synced {
            self.set_error(None, None, cx);
            return;
        }
        let types = self.document.read(cx).scene().types_arc();
        let loaded = match SceneDocument::from_qml_with_types(&text, types) {
            Ok(loaded) => loaded,
            Err(err) => {
                let mark = match &err {
                    LoadError::Syntax { line, column, .. } => Some(Diagnostic {
                        line: line.saturating_sub(1),
                        column: column.saturating_sub(1),
                        message: err.to_string(),
                    }),
                    _ => None,
                };
                self.set_error(Some(err.to_string()), mark, cx);
                return;
            }
        };
        let offsets = loaded.offsets;
        let new_doc = loaded.document;
        let result = self.document.update(cx, |doc, cx| {
            // Keep the selection on items that still exist.
            let keep: Vec<ItemId> = doc
                .selection()
                .read(cx)
                .items()
                .iter()
                .copied()
                .filter(|id| new_doc.contains(*id))
                .collect();
            if new_doc == *doc.scene() && new_doc.to_qml() == doc.scene().to_qml() {
                return Ok(false);
            }
            doc.transact("Edit code", Some(keep), cx, |tx| {
                tx.apply(Op::ReplaceDocument {
                    document: Box::new(new_doc),
                })
            })
            .map(|_| true)
        });
        match result {
            Ok(changed) => {
                self.skip_change = changed;
                self.synced = text;
                self.ranges = Some(object_ranges(&self.synced, &offsets));
                self.conflict = false;
                self.set_error(None, None, cx);
                if self.preview_on {
                    let text = self.synced.clone();
                    self.update_preview(&text, cx);
                }
            }
            Err(err) => self.set_error(Some(err.to_string()), None, cx),
        }
    }

    fn set_error(
        &mut self,
        error: Option<String>,
        mark: Option<Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        self.error = error;
        self.editor.update(cx, |editor, cx| {
            editor.diagnostic = mark;
            cx.notify();
        });
        cx.notify();
    }

    // Selection both ways.

    fn ranges(&mut self, cx: &App) -> Option<&HashMap<ItemId, Range<usize>>> {
        if self.editor.read(cx).text() != self.synced {
            return None;
        }
        if self.ranges.is_none() {
            let types = self.document.read(cx).scene().types_arc();
            let loaded = SceneDocument::from_qml_with_types(&self.synced, types).ok()?;
            self.ranges = Some(object_ranges(&self.synced, &loaded.offsets));
        }
        self.ranges.as_ref()
    }

    /// Selects the innermost item whose code holds the cursor.
    fn select_item_at_cursor(&mut self, cx: &mut Context<Self>) {
        let cursor = self.editor.read(cx).buffer().cursor();
        let Some(ranges) = self.ranges(cx) else {
            return;
        };
        let Some(id) = ranges
            .iter()
            .filter(|(_, r)| r.start <= cursor && cursor <= r.end)
            .max_by_key(|(_, r)| r.start)
            .map(|(id, _)| *id)
        else {
            return;
        };
        let selection = self.document.read(cx).selection().clone();
        if selection.read(cx).items() != [id] {
            selection.update(cx, |s, cx| s.set(vec![id], cx));
        }
    }

    /// The word at the cursor, when the code editor has focus.
    pub fn word_at_cursor(&self, window: &Window, cx: &App) -> Option<String> {
        let editor = self.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window) {
            return None;
        }
        crate::help::word_at(editor.text(), editor.cursor()).map(str::to_string)
    }

    /// Sends what the live preview prints to the output log.
    pub fn set_output(&mut self, sink: crate::output::Sink) {
        self.output = Some(sink.clone());
        self.preview.set_output(sink);
    }

    /// What keeps the code from applying, and the UI file rules it breaks, each with its
    /// 0-based line when known.
    pub fn problems(&self, cx: &App) -> Vec<(String, Option<usize>)> {
        let mut out = Vec::new();
        if let Some(error) = &self.error {
            let line = self.editor.read(cx).diagnostic.as_ref().map(|d| d.line);
            out.push((error.clone(), line));
        }
        out.extend(
            self.issues
                .iter()
                .map(|issue| (issue.message.clone(), Some(issue.line))),
        );
        out
    }

    /// Puts the cursor at the start of 0-based `line` and focuses the editor.
    pub fn reveal_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text();
        let start = text
            .split_inclusive('\n')
            .take(line)
            .map(str::len)
            .sum::<usize>()
            .min(text.len());
        let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
        self.editor
            .update(cx, |editor, cx| editor.select(start..end, cx));
        window.focus(&self.editor.focus_handle(cx), cx);
    }

    /// Puts the cursor on the item's code and focuses the editor.
    pub fn reveal(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.stale || self.refresh_task.is_some() {
            self.refresh(cx);
        }
        let range = self
            .ranges(cx)
            .and_then(|r| r.get(&id).cloned())
            .or_else(|| {
                // The code has edits of its own: look for the item's id.
                let name = self.document.read(cx).scene().item(id)?.name.clone();
                find_id_line(self.editor.read(cx).text(), &name)
            });
        if let Some(range) = range {
            let text = self.editor.read(cx).text();
            let word_end = text[range.start..]
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .map_or(text.len(), |n| range.start + n);
            self.editor
                .update(cx, |editor, cx| editor.select(range.start..word_end, cx));
        }
        window.focus(&self.editor.focus_handle(cx), cx);
    }

    // Find, replace and rename.

    fn open_bar(&mut self, bar: Bar, window: &mut Window, cx: &mut Context<Self>) {
        self.bar = bar;
        let selected = self.editor.read(cx).buffer().selected_text().to_string();
        match bar {
            Bar::Find | Bar::Replace => {
                if !selected.is_empty() && !selected.contains('\n') {
                    self.find_field.update(cx, |f, cx| f.set_text(selected, cx));
                }
                window.focus(&self.find_field.focus_handle(cx), cx);
            }
            Bar::Rename => {
                let editor = self.editor.read(cx);
                let buffer = editor.buffer();
                let word = buffer.word_at(buffer.cursor());
                let word = buffer.text()[word].to_string();
                let is_code = highlight::tokens(buffer.text()).iter().any(|t| {
                    t.kind.is_code()
                        && t.kind != Kind::Punctuation
                        && buffer.text()[t.range.clone()] == word
                });
                if word.is_empty() || !is_code {
                    self.bar = Bar::None;
                    return;
                }
                self.rename_field
                    .update(cx, |f, cx| f.set_text(word.clone(), cx));
                self.renaming = Some(word);
                window.focus(&self.rename_field.focus_handle(cx), cx);
            }
            Bar::None => {}
        }
        self.update_matches(cx);
        cx.notify();
    }

    fn close_bar(&mut self, _: &CloseBar, window: &mut Window, cx: &mut Context<Self>) {
        self.bar = Bar::None;
        self.renaming = None;
        self.update_matches(cx);
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn query(&self, cx: &App) -> String {
        if matches!(self.bar, Bar::Find | Bar::Replace) {
            self.find_field.read(cx).text().to_string()
        } else {
            String::new()
        }
    }

    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        self.editor.update(cx, |editor, cx| {
            editor.highlights = if query.is_empty() {
                Vec::new()
            } else {
                editor.buffer().matches(&query)
            };
            cx.notify();
        });
        cx.notify();
    }

    fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if query.is_empty() {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            let mut buffer_found = false;
            editor.edit(cx, |b| buffer_found = b.find(&query, forward));
            let _ = buffer_found;
        });
    }

    fn find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bar(Bar::Find, window, cx);
    }
    fn find_replace(&mut self, _: &FindReplace, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bar(Bar::Replace, window, cx);
    }
    fn find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        self.find_step(true, cx);
    }
    fn find_previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.find_step(false, cx);
    }

    fn replace(&mut self, all: bool, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let with = self.replace_field.read(cx).text().to_string();
        if query.is_empty() {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            editor.edit(cx, |b| {
                if all {
                    b.replace_all(&query, &with);
                } else {
                    b.replace_one(&query, &with);
                }
            })
        });
    }

    fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bar(Bar::Rename, window, cx);
    }

    fn confirm_rename(&mut self, _: &ConfirmRename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.renaming.take() else {
            return;
        };
        let to = self.rename_field.read(cx).text().trim().to_string();
        let valid = to.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && to.chars().all(|c| c.is_alphanumeric() || c == '_');
        if valid && to != from {
            self.editor.update(cx, |editor, cx| {
                editor.edit(cx, |b| {
                    b.rename_symbol(&from, &to);
                })
            });
            // Apply at once, so the design shows the new name, and keep a renamed
            // item selected.
            let renamed_selected = {
                let doc = self.document.read(cx);
                doc.selection()
                    .read(cx)
                    .items()
                    .iter()
                    .any(|id| doc.scene().item(*id).is_some_and(|item| item.name == from))
            };
            self.apply_task = None;
            self.apply(cx);
            if renamed_selected {
                let doc = self.document.read(cx);
                if let Some(id) = doc.scene().find_by_name(&to).map(|item| item.id) {
                    let selection = doc.selection().clone();
                    selection.update(cx, |s, cx| s.set(vec![id], cx));
                }
            }
        }
        self.close_bar(&CloseBar, window, cx);
    }

    fn reformat(&mut self, _: &Reformat, _: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.edit(cx, |b| b.reformat()));
    }

    // Live preview.

    pub fn preview_on(&self) -> bool {
        self.preview_on
    }

    /// Whether the preview window is open: the user may have closed it.
    fn preview_running(&mut self, cx: &mut Context<Self>) -> bool {
        self.player.is_open(cx) || self.preview.is_running()
    }

    /// Starts or stops the live preview. Returns an error to show if it cannot start.
    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.preview_on && self.preview_running(cx) {
            self.preview.stop();
            self.player.close(cx);
            self.preview_on = false;
            cx.notify();
            return Ok(());
        }
        let text = self.document.read(cx).scene().to_qml();
        self.preview_on = true;
        let result = self.show_preview(&text, cx);
        if result.is_err() {
            self.preview_on = false;
        }
        cx.notify();
        result
    }

    /// Starts the preview, or restarts it if it runs, so that a change of recording takes
    /// effect.
    pub fn restart_preview(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if !(self.preview_on && self.preview_running(cx)) {
            return self.toggle_preview(cx);
        }
        let text = self.document.read(cx).scene().to_qml();
        self.show_preview(&text, cx)
    }

    /// Shows `text` in the Design Player's window; while the performance monitor
    /// records, in Qt's runtime instead, whose frame timing it measures.
    fn show_preview(&mut self, text: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let path = self.document.read(cx).path().map(|p| p.to_path_buf());
        if crate::profiler::recording() {
            self.player.close(cx);
            return self
                .preview
                .show(preview::system_runtime(), path.as_deref(), text);
        }
        self.preview.stop();
        let types = match &path {
            Some(path) => crate::files::file_types(path),
            None => scene::TypeRegistry::builtin(),
        };
        let mut scene = scene::SceneDocument::from_qml_with_types(text, std::sync::Arc::new(types))
            .map_err(|err| format!("The preview could not read the design: {err}"))?
            .document;
        // Simulated data shows as it does on the canvas.
        let current = self.document.read(cx).scene();
        scene.set_globals(current.globals().clone());
        scene.set_models(current.models().clone());
        let dir = path
            .as_deref()
            .and_then(|p| p.parent())
            .map(|d| d.to_path_buf());
        let title = path
            .as_deref()
            .and_then(|p| p.file_name())
            .map_or("Live Preview".to_string(), |name| {
                format!("Live Preview · {}", name.to_string_lossy())
            });
        self.player
            .show(&title, scene, dir, self.output.clone(), cx)
    }

    fn update_preview(&mut self, text: &str, cx: &mut Context<Self>) {
        // The user closed the preview window: stop following edits.
        if !self.preview_running(cx) {
            self.preview_on = false;
            return;
        }
        if let Err(err) = self.show_preview(text, cx) {
            self.preview_on = false;
            self.document
                .update(cx, |doc, cx| doc.report_error(err, cx));
        }
    }

    // Rendering.

    fn status(&self, cx: &App) -> (String, gpui::Hsla) {
        if let Some(error) = &self.error {
            return (error.clone(), gpui::red());
        }
        if self.apply_task.is_some() {
            return ("Applying…".into(), theme::text_muted());
        }
        if self.has_unapplied_edits(cx) {
            return ("Edits not applied".into(), theme::text_muted());
        }
        ("In sync with the design".into(), theme::text_muted())
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, color) = self.status(cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(theme::PANEL_HEADER_HEIGHT)
            .px_2()
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(color)
                    .child(status),
            )
            .when(self.conflict, |el| {
                el.child(
                    small_button("code-use-design", "Use design", true)
                        .on_click(cx.listener(|this, _, _, cx| this.use_design(cx))),
                )
            })
            .child(
                small_button("code-find", "Find", true).on_click(
                    cx.listener(|this, _, window, cx| this.open_bar(Bar::Find, window, cx)),
                ),
            )
            .child(small_button("code-replace", "Replace", true).on_click(
                cx.listener(|this, _, window, cx| this.open_bar(Bar::Replace, window, cx)),
            ))
            .child(small_button("code-rename", "Rename", true).on_click(
                cx.listener(|this, _, window, cx| this.open_bar(Bar::Rename, window, cx)),
            ))
            .child(
                small_button("code-reformat", "Reformat", true).on_click(
                    cx.listener(|this, _, window, cx| this.reformat(&Reformat, window, cx)),
                ),
            )
    }

    fn bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let field = |entity: &Entity<TextField>| div().w(px(200.)).h(px(22.)).child(entity.clone());
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(theme::panel_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::text_muted())
            .key_context("CodeBar");
        match self.bar {
            Bar::None => None,
            Bar::Find | Bar::Replace => {
                let count = self.editor.read(cx).highlights.len();
                let query_empty = self.find_field.read(cx).text().is_empty();
                Some(
                    row.key_context("CodeFind")
                        .child(field(&self.find_field))
                        .when(self.bar == Bar::Replace, |row| {
                            row.child(field(&self.replace_field))
                                .child(small_button("code-replace-one", "Replace", true).on_click(
                                    cx.listener(|this, _, _, cx| this.replace(false, cx)),
                                ))
                                .child(
                                    small_button("code-replace-all", "All", true).on_click(
                                        cx.listener(|this, _, _, cx| this.replace(true, cx)),
                                    ),
                                )
                        })
                        .child(
                            small_button("code-prev", "↑", true)
                                .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
                        )
                        .child(
                            small_button("code-next", "↓", true)
                                .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
                        )
                        .child(if query_empty {
                            String::new()
                        } else {
                            format!("{count} matches")
                        })
                        .child(div().flex_1())
                        .child(small_button("code-close-bar", "✕", true).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.close_bar(&CloseBar, window, cx)
                            }),
                        ))
                        .into_any_element(),
                )
            }
            Bar::Rename => Some(
                row.key_context("CodeRename")
                    .child(format!(
                        "Rename \"{}\" to",
                        self.renaming.clone().unwrap_or_default()
                    ))
                    .child(field(&self.rename_field))
                    .child(
                        small_button("code-rename-ok", "Rename", true).on_click(cx.listener(
                            |this, _, window, cx| this.confirm_rename(&ConfirmRename, window, cx),
                        )),
                    )
                    .child(div().flex_1())
                    .child(small_button("code-close-bar", "✕", true).on_click(
                        cx.listener(|this, _, window, cx| this.close_bar(&CloseBar, window, cx)),
                    ))
                    .into_any_element(),
            ),
        }
    }

    fn issues_list(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.issues.is_empty() {
            return None;
        }
        let rows = self.issues.iter().enumerate().map(|(i, issue)| {
            let (line, column) = (issue.line, issue.column);
            div()
                .id(("ui-issue", i))
                .px_2()
                .py(px(2.))
                .cursor_pointer()
                .hover(|r| r.bg(theme::header_bg()))
                .child(SharedString::from(format!(
                    "Line {}: {}",
                    line + 1,
                    issue.message
                )))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.editor.update(cx, |editor, cx| {
                        let at = editor.buffer().offset_at(line, column);
                        editor.select(at..at, cx);
                    });
                    window.focus(&this.editor.focus_handle(cx), cx);
                }))
        });
        Some(
            div()
                .id("ui-issues")
                .flex_none()
                .max_h(px(96.))
                .overflow_y_scroll()
                .border_t_1()
                .border_color(theme::border())
                .bg(theme::panel_bg())
                .text_xs()
                .text_color(gpui::hsla(0.12, 0.8, 0.6, 1.))
                .child(
                    div()
                        .px_2()
                        .py(px(2.))
                        .text_color(theme::text_muted())
                        .child(format!("UI file rules: {} issues", self.issues.len())),
                )
                .children(rows),
        )
    }
}

/// The byte range of each item's object, from its type name to its closing brace.
pub fn object_ranges(
    text: &str,
    offsets: &HashMap<ItemId, usize>,
) -> HashMap<ItemId, Range<usize>> {
    let tokens = highlight::tokens(text);
    offsets
        .iter()
        .filter_map(|(id, start)| {
            let first = tokens.partition_point(|t| t.range.start < *start);
            let mut depth = 0;
            for t in &tokens[first..] {
                if t.kind != Kind::Punctuation {
                    continue;
                }
                match &text[t.range.clone()] {
                    "{" => depth += 1,
                    "}" => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((*id, *start..t.range.end));
                        }
                    }
                    _ => {}
                }
            }
            None
        })
        .collect()
}

/// The `id: name` binding for `name`, outside strings and comments.
fn find_id_line(text: &str, name: &str) -> Option<Range<usize>> {
    let tokens = highlight::tokens(text);
    let code: Vec<_> = tokens.iter().filter(|t| t.kind.is_code()).collect();
    code.windows(3).find_map(|w| {
        (&text[w[0].range.clone()] == "id"
            && &text[w[1].range.clone()] == ":"
            && &text[w[2].range.clone()] == name)
            .then(|| w[0].range.start..w[2].range.end)
    })
}

impl Focusable for CodeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("CodeView")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::find))
            .on_action(cx.listener(Self::find_replace))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::close_bar))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(|this, _: &ToggleBreakpoint, _, cx| {
                let line = this.cursor_line(cx);
                this.toggle_breakpoint(line, cx);
            }))
            .on_action(cx.listener(Self::confirm_rename))
            .on_action(cx.listener(Self::reformat))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .child(self.header(cx))
            .children(self.bar(cx))
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
            .children(self.issues_list(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Selection;
    use gpui::TestAppContext;

    const QML: &str = "import QtQuick\n\nRectangle {\n    id: root\n    width: 200\n    height: 100\n\n    Text {\n        id: label\n        text: \"Hi\"\n    }\n}\n";

    #[gpui::test]
    async fn code_and_design_stay_in_step(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|window, cx| {
            let selection = cx.new(|_| Selection::default());
            let scene = SceneDocument::from_qml(QML).unwrap().document;
            let document = cx.new(|_| Document::new(scene, selection));
            let mut view = CodeView::new(document, window, cx);
            view.set_visible(true, cx);
            view
        });
        // Typing a valid change applies it to the design as one undo step.
        view.update_in(cx, |view, _, cx| {
            assert_eq!(view.editor.read(cx).text(), QML);
            view.editor.update(cx, |editor, cx| {
                editor.edit(cx, |b| {
                    let at = QML.find("200").unwrap();
                    b.replace(at..at + 3, "320", false);
                })
            });
            view.apply(cx);
            let doc = view.document.read(cx);
            let root = doc.scene().root();
            assert_eq!(
                doc.resolve(root, "width"),
                Some(scene::PropValue::Number(320.))
            );
            assert_eq!(doc.undo_label(), Some("Edit code"));
            assert!(!view.has_unapplied_edits(cx));
        });
        // A syntax error is marked and leaves the design alone.
        view.update_in(cx, |view, _, cx| {
            view.editor.update(cx, |editor, cx| {
                editor.edit(cx, |b| {
                    let at = b.text().find("height").unwrap();
                    b.replace(at..at, "{{ ", false);
                })
            });
            view.apply(cx);
            assert!(view.error.is_some());
            assert_eq!(
                view.editor.read(cx).diagnostic.as_ref().map(|d| d.line),
                Some(5)
            );
            // Fix it again.
            view.editor.update(cx, |editor, cx| {
                editor.edit(cx, |b| {
                    b.undo();
                })
            });
            view.apply(cx);
            assert!(view.error.is_none());
        });
        // A design edit rewrites the text.
        view.update_in(cx, |view, _, cx| {
            let root = view.document.read(cx).scene().root();
            view.document.update(cx, |doc, cx| {
                doc.set_prop(root, "height", Some(scene::PropValue::Number(150.)), cx)
                    .unwrap()
            });
        });
        cx.run_until_parked();
        cx.executor().advance_clock(REFRESH_DELAY * 2);
        cx.run_until_parked();
        view.update_in(cx, |view, window, cx| {
            assert!(view.editor.read(cx).text().contains("height: 150"));
            // Jump to code puts the cursor on the item's object, and moving the cursor
            // into an object selects its item.
            let label = view
                .document
                .read(cx)
                .scene()
                .find_by_name("label")
                .unwrap()
                .id;
            view.reveal(label, window, cx);
            let cursor = view.editor.read(cx).buffer().selection();
            assert_eq!(&view.editor.read(cx).text()[cursor], "Text");
            view.select_item_at_cursor(cx);
            let selection = view.document.read(cx).selection().read(cx).items().to_vec();
            assert_eq!(selection, vec![label]);
        });
    }

    #[test]
    fn finds_object_ranges_and_ids() {
        let loaded = SceneDocument::from_qml(QML).unwrap();
        let ranges = object_ranges(QML, &loaded.offsets);
        let label = loaded.document.find_by_name("label").unwrap().id;
        assert!(
            QML[ranges[&label].clone()].starts_with("Text {")
                && QML[ranges[&label].clone()].ends_with('}')
        );
        assert_eq!(&QML[find_id_line(QML, "label").unwrap()], "id: label");
    }
}
