//! The root view: toolbar on top, the four panels in the middle, status bar at the bottom.
//!
//! The workspace creates the shared `Document` and `Selection` entities and hands each
//! panel a handle. It handles the editor-wide actions, such as undo and redo, and new,
//! open and save.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, AnyView, App, Context, Entity, FocusHandle, Focusable, IntoElement,
    Render, SharedString, Task, Window,
};
use scene::sample;

use crate::actions::{
    Cancel, CloseFile, DeleteSelection, EditAnnotation, EditFileAnnotation, EditListModel,
    IsolateSelection, JumpToCode, NewFile, NewFileFromTemplate, NewProject, OpenFile, Redo, Save,
    SaveAs, ShowAll, ShowDesign, ShowWelcome, TogglePreview, ToggleSimulatedData, Undo,
};
use crate::annotation_editor::{AnnotationEditor, AnnotationTarget};
use crate::code::view::CodeView;
use crate::commands;
use crate::design_tokens::TokenStore;
use crate::dock::{
    self,
    host::{DockEvent, DockHost, TitleFn},
    layout::ViewId,
    workspaces::Workspaces,
};
use crate::document::Document;
use crate::easing_editor::EasingEditor;
use crate::files;
use crate::list_model_editor::ListModelEditor;
use crate::new_dialog::{NewDialog, NewKind};
use crate::panels::{
    assets::AssetsView,
    canvas::Canvas,
    components::Components,
    connections::ConnectionsView,
    curves::CurvesView,
    files::{FileSystemView, OpenDocumentsView, ProjectsView},
    issues::{IssueEvent, IssuesView},
    navigator::Navigator,
    output::OutputView,
    properties::Properties,
    small_button,
    states::StatesView,
    timeline::Timeline,
    tokens::TokensView,
    transitions::TransitionsView,
    translations::TranslationsView,
};
use crate::recent::{self, RecentProjects};
use crate::selection::Selection;
use crate::theme;
use crate::translations::TranslationStore;
use crate::welcome::Welcome;

pub struct Workspace {
    document: Entity<Document>,
    focus_handle: FocusHandle,
    properties: Entity<Properties>,
    timeline: Entity<Timeline>,
    easing_editor: Entity<EasingEditor>,
    annotation_editor: Entity<AnnotationEditor>,
    list_model_editor: Entity<ListModelEditor>,
    /// Keeps the open file's placeholder data on the canvas.
    placeholders: Entity<crate::placeholder::PlaceholderStore>,
    states: Entity<StatesView>,
    transitions: Entity<TransitionsView>,
    connections: Entity<ConnectionsView>,
    code: Entity<CodeView>,
    #[cfg_attr(not(test), allow(dead_code))]
    components: Entity<Components>,
    #[cfg_attr(not(test), allow(dead_code))]
    assistant: Entity<crate::panels::assistant::AssistantView>,
    #[cfg_attr(not(test), allow(dead_code))]
    effect_composer: Entity<crate::panels::effect_composer::EffectComposerView>,
    dock: Entity<DockHost>,
    pub(crate) new_dialog: Entity<NewDialog>,
    welcome: Entity<Welcome>,
    /// Whether the Welcome page shows instead of the editor.
    show_welcome: bool,
    /// The UI tour's step, while it runs.
    tour: Option<usize>,
    /// Where the toolbar was last drawn, for the tour to point at.
    toolbar_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    menu_bar: Entity<crate::menu_bar::MenuBar>,
    preferences: Entity<crate::preferences::Preferences>,
    canvas: Entity<Canvas>,
    issues: Entity<IssuesView>,
    output: Entity<crate::output::OutputLog>,
    debugger: Entity<crate::debugger::Debugger>,
    /// An information dialog: About, or the keyboard shortcuts.
    info: Option<Info>,
    /// Set while a new, open or save flow is waiting on a dialog or the disk, so pressing
    /// the shortcut again does not stack a second dialog on top.
    file_busy: Rc<Cell<bool>>,
    /// The window title last set, to avoid setting it on every frame.
    window_title: String,
    /// The project started with Run.
    runner: crate::run::Runner,
    /// Files shown, for Back and Forward.
    visits: crate::run::Visits,
    /// The open-file switcher's list is showing.
    file_menu: bool,
}

/// What the information dialog shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Info {
    About,
    Shortcuts,
}

/// Shortcuts that act inside one view, for the shortcuts list.
const VIEW_SHORTCUTS: &[(&str, &str, &str)] = &[
    ("2D", "Zoom to 100%", "ctrl-1"),
    ("2D", "Fit selection", "ctrl-2"),
    ("2D", "Isolate selection", "shift-b"),
    ("2D", "Show all", "alt-b"),
    ("Navigator", "Isolate selection", "shift-b"),
    ("Navigator", "Show all", "alt-b"),
    ("Timeline", "Play or pause", "space"),
    ("Timeline", "Delete keyframe", "delete"),
    ("Code", "Find", "ctrl-f"),
    ("Code", "Find and replace", "ctrl-h"),
    ("Code", "Find next", "f3"),
    ("Code", "Find previous", "shift-f3"),
    ("2D", "Go into component", "f2"),
    ("Navigator", "Go into component", "f2"),
    ("Code", "Rename", "f2"),
    ("Code", "Toggle breakpoint", "f9"),
    ("Code", "Reformat", "ctrl-shift-i"),
    ("Code", "Toggle comment", "ctrl-/"),
    ("Code", "Show completions", "ctrl-space"),
];

impl Workspace {
    /// Opens `path` if given; otherwise starts with the sample scene.
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The Welcome page greets a start without a file.
        let preferences = cx.new(|_| {
            crate::preferences::Preferences::new(if cfg!(test) {
                None
            } else {
                crate::settings::Settings::default_path()
            })
        });
        cx.observe(&preferences, |_, _, cx| cx.notify()).detach();
        let show_welcome =
            path.is_none() && !cfg!(test) && preferences.read(cx).settings().show_welcome;
        let selection = cx.new(|_| Selection::default());
        let document = cx.new(|_| Document::new(sample::screen01(), selection.clone()));
        let tokens = cx.new(|cx| TokenStore::new(document.clone(), cx));
        let translations = cx.new(|cx| TranslationStore::new(document.clone(), cx));
        let placeholders =
            cx.new(|cx| crate::placeholder::PlaceholderStore::new(document.clone(), cx));
        let properties =
            cx.new(|cx| Properties::new(document.clone(), selection.clone(), tokens.clone(), cx));
        let states = cx.new(|cx| StatesView::new(document.clone(), cx));
        let easing_editor = cx.new(|_| EasingEditor::new(document.clone()));
        let annotation_editor = cx.new(|_| AnnotationEditor::new(document.clone()));
        let list_model_editor = cx.new(|_| ListModelEditor::new(document.clone()));
        let timeline = cx.new(|cx| Timeline::new(document.clone(), easing_editor.clone(), cx));
        let curves = cx.new(|cx| CurvesView::new(document.clone(), easing_editor.clone(), cx));
        let transitions =
            cx.new(|cx| TransitionsView::new(document.clone(), easing_editor.clone(), cx));
        let connections =
            cx.new(|cx| ConnectionsView::new(document.clone(), selection.clone(), cx));
        let code = cx.new(|cx| CodeView::new(document.clone(), window, cx));
        let recent = cx.new(|_| {
            RecentProjects::load(if cfg!(test) {
                None
            } else {
                recent::default_path()
            })
        });
        let new_dialog = cx.new(|_| NewDialog::new(document.clone()));
        let welcome = cx.new(|cx| Welcome::new(document.clone(), recent.clone(), cx));
        // Each file opened or saved goes on the recent list, and leaves the Welcome page.
        let mut last_path = None;
        cx.observe(&document, move |this, document, cx| {
            let path = document.read(cx).path().map(PathBuf::from);
            if path != last_path {
                if let Some(path) = &path {
                    let entry = recent::entry_for(path);
                    recent.update(cx, |recent, cx| {
                        recent.record(entry);
                        cx.notify();
                    });
                    this.show_welcome = false;
                    this.visits.visit(path);
                }
                last_path = path;
            }
        })
        .detach();
        if let Some(path) = path {
            files::open_path(document.clone(), path, cx).detach();
        }

        // Closing the window with unsaved changes asks first.
        let closing = Rc::new(Cell::new(false));
        window.on_window_should_close(cx, {
            let document = document.clone();
            let properties = properties.clone();
            let states = states.clone();
            let transitions = transitions.clone();
            let timeline = timeline.clone();
            let connections = connections.clone();
            let code = code.clone();
            move |window, cx| {
                if closing.get() {
                    return true;
                }
                properties.update(cx, |properties, cx| properties.commit_drafts(cx));
                states.update(cx, |states, cx| states.commit_drafts(cx));
                transitions.update(cx, |transitions, cx| transitions.commit_drafts(cx));
                timeline.update(cx, |timeline, cx| timeline.commit_drafts(cx));
                connections.update(cx, |connections, cx| connections.commit_drafts(cx));
                code.update(cx, |code, cx| code.commit_drafts(cx));
                if document.read(cx).dirty_files().is_empty() {
                    return true;
                }
                let confirm = files::confirm_discard_all(document.clone(), window, cx);
                let closing = closing.clone();
                window
                    .spawn(cx, async move |cx| {
                        if confirm.await {
                            closing.set(true);
                            cx.update(|window, _| window.remove_window()).ok();
                        }
                    })
                    .detach();
                false
            }
        });

        let navigator = cx.new(|cx| Navigator::new(document.clone(), selection.clone(), cx));
        let assets = cx.new(|cx| AssetsView::new(document.clone(), cx));
        let components = cx.new(|cx| Components::new(document.clone(), window, cx));
        let canvas = cx.new(|cx| Canvas::new(document.clone(), selection.clone(), cx));
        let projects = cx.new(|cx| ProjectsView::new(document.clone(), cx));
        let file_system = cx.new(|cx| FileSystemView::new(document.clone(), cx));
        let open_documents = cx.new(|cx| OpenDocumentsView::new(document.clone(), cx));
        let tokens_view = cx.new(|cx| TokensView::new(tokens.clone(), document.clone(), cx));
        let translations_view =
            cx.new(|cx| TranslationsView::new(translations.clone(), document.clone(), window, cx));
        let output = cx.new(crate::output::OutputLog::new);
        code.update(cx, |code, cx| code.set_output(output.read(cx).sink()));
        let sink = output.read(cx).sink();
        placeholders.update(cx, |store, _| store.set_output(sink));
        canvas.update(cx, |canvas, cx| {
            canvas.set_placeholders(placeholders.clone(), cx);
            canvas.set_output(output.read(cx).sink());
        });
        // Every status bar message goes to the output log too.
        let mut reported = 0;
        cx.observe(&document, move |this, document, cx| {
            let doc = document.read(cx);
            if doc.errors_reported() != reported {
                reported = doc.errors_reported();
                let text = doc.last_error().unwrap_or_default().to_string();
                this.output.update(cx, |log, cx| {
                    log.push(crate::output::Source::Editor, true, text, cx)
                });
            }
        })
        .detach();
        let issues = cx.new(|cx| IssuesView::new(document.clone(), code.clone(), cx));
        cx.observe(&issues, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(
            &issues,
            window,
            |this, _, event: &IssueEvent, window, cx| {
                let IssueEvent::Reveal { item, line } = event;
                this.reveal_issue(*item, *line, window, cx);
            },
        )
        .detach();
        let output_view = cx.new(|cx| OutputView::new(output.clone(), cx));
        let debugger = cx.new(crate::debugger::Debugger::new);
        debugger.update(cx, |d, cx| {
            d.set_output(output.read(cx).sink());
        });
        code.update(cx, |code, cx| code.set_debugger(debugger.clone(), cx));
        // Stopping at a breakpoint shows its line in Code.
        cx.subscribe_in(
            &debugger,
            window,
            |this, _, event: &crate::debugger::DebuggerEvent, window, cx| {
                let crate::debugger::DebuggerEvent::Paused(line) = event;
                this.reveal_issue(None, Some(*line), window, cx);
            },
        )
        .detach();
        let debugger_view = cx.new(|cx| {
            crate::panels::debugger::DebuggerView::new(
                debugger.clone(),
                document.clone(),
                window,
                cx,
            )
        });
        let performance_view =
            cx.new(|cx| crate::panels::performance::PerformanceView::new(output.clone(), cx));
        let assistant =
            cx.new(|cx| crate::panels::assistant::AssistantView::new(document.clone(), window, cx));
        let effect_composer = cx.new(|cx| {
            crate::panels::effect_composer::EffectComposerView::new(document.clone(), window, cx)
        });
        let views: HashMap<ViewId, AnyView> = [
            (ViewId::Navigator, AnyView::from(navigator.clone())),
            (ViewId::Components, components.clone().into()),
            (ViewId::Assets, assets.clone().into()),
            (ViewId::Canvas, canvas.clone().into()),
            (ViewId::Code, code.clone().into()),
            (ViewId::Properties, properties.clone().into()),
            (ViewId::States, states.clone().into()),
            (ViewId::Transitions, transitions.clone().into()),
            (ViewId::Timeline, timeline.clone().into()),
            (ViewId::Curves, curves.clone().into()),
            (ViewId::Connections, connections.clone().into()),
            (ViewId::Projects, projects.into()),
            (ViewId::FileSystem, file_system.into()),
            (ViewId::OpenDocuments, open_documents.into()),
            (ViewId::DesignTokens, tokens_view.into()),
            (ViewId::Translations, translations_view.into()),
            (ViewId::Issues, issues.clone().into()),
            (ViewId::Output, output_view.into()),
            (ViewId::Performance, performance_view.into()),
            (ViewId::Debugger, debugger_view.into()),
            (ViewId::Assistant, assistant.clone().into()),
            (ViewId::EffectComposer, effect_composer.clone().into()),
        ]
        .into_iter()
        .collect();
        let workspaces = if cfg!(test) {
            Workspaces::builtin()
        } else {
            Workspaces::load(dock::workspaces::default_path())
        };
        let title_doc = document.clone();
        let title: TitleFn = Box::new(move |view, cx| view_title(view, &title_doc, cx));
        let dock = cx.new(|_| DockHost::new(workspaces, views, title));
        cx.subscribe(&dock, |this, _, _: &DockEvent, cx| this.layout_changed(cx))
            .detach();
        cx.observe(&dock, |_, _, cx| cx.notify()).detach();
        let shown = dock.read(cx).layout().is_shown(ViewId::Code);
        code.update(cx, |code, cx| code.set_visible(shown, cx));

        Self {
            focus_handle: cx.focus_handle(),
            properties,
            timeline,
            easing_editor,
            annotation_editor,
            list_model_editor,
            placeholders,
            states,
            transitions,
            connections,
            code,
            components,
            assistant,
            effect_composer,
            dock,
            document,
            new_dialog,
            welcome,
            show_welcome,
            tour: None,
            toolbar_bounds: std::rc::Rc::default(),
            menu_bar: cx.new(|_| crate::menu_bar::MenuBar::new()),
            preferences,
            canvas: canvas.clone(),
            issues,
            output,
            debugger,
            info: None,
            file_busy: Rc::new(Cell::new(false)),
            window_title: String::new(),
            runner: crate::run::Runner::default(),
            visits: crate::run::Visits::default(),
            file_menu: false,
        }
    }

    #[cfg(test)]
    pub fn canvas(&self) -> &Entity<Canvas> {
        &self.canvas
    }

    #[cfg(any(test, target_family = "wasm"))]
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    #[cfg(test)]
    pub fn connections(&self) -> &Entity<ConnectionsView> {
        &self.connections
    }

    #[cfg(test)]
    pub fn show_view(&mut self, view: ViewId, cx: &mut Context<Self>) {
        self.dock.update(cx, |dock, cx| dock.activate(view, cx));
        self.layout_changed(cx);
    }

    #[cfg(test)]
    pub fn components(&self) -> &Entity<Components> {
        &self.components
    }

    /// Writes the project's CMake build files and entry points (File > Generate Build
    /// Files), and says what was written in Output.
    pub fn generate_build_files(&mut self, cx: &mut Context<Self>) {
        let project = self
            .document
            .read(cx)
            .path()
            .and_then(crate::handoff::find_project);
        let result = match project {
            Some(project) => crate::handoff::write(&project).map(|written| written.summary()),
            None => Err(
                "The open file is not in a project: no .qmlproject in its folder or above.".into(),
            ),
        };
        let (error, text) = match result {
            Ok(summary) => (false, summary),
            Err(message) => (true, message),
        };
        self.output.update(cx, |log, cx| {
            log.push(crate::output::Source::Editor, error, text.clone(), cx)
        });
        if error {
            self.document
                .update(cx, |doc, cx| doc.report_error(text, cx));
        }
    }

    #[cfg(test)]
    pub fn code(&self) -> &Entity<CodeView> {
        &self.code
    }

    #[cfg(test)]
    pub fn debugger(&self) -> &Entity<crate::debugger::Debugger> {
        &self.debugger
    }

    #[cfg(test)]
    pub fn output(&self) -> &Entity<crate::output::OutputLog> {
        &self.output
    }

    /// Runs a new, open or save flow, unless one is already running. Text typed into a
    /// property field but not yet entered is committed first, so it is saved (or counts
    /// as an unsaved change).
    fn run_file_flow<T: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        flow: impl FnOnce(Entity<Document>, &mut Window, &mut App) -> Task<T>,
    ) {
        if self.file_busy.get() {
            return;
        }
        self.properties
            .update(cx, |properties, cx| properties.commit_drafts(cx));
        self.states
            .update(cx, |states, cx| states.commit_drafts(cx));
        self.transitions
            .update(cx, |transitions, cx| transitions.commit_drafts(cx));
        self.timeline
            .update(cx, |timeline, cx| timeline.commit_drafts(cx));
        self.connections
            .update(cx, |connections, cx| connections.commit_drafts(cx));
        self.code.update(cx, |code, cx| code.commit_drafts(cx));
        self.file_busy.set(true);
        let task = flow(self.document.clone(), window, cx);
        let busy = self.file_busy.clone();
        cx.spawn(async move |this, cx| {
            task.await;
            busy.set(false);
            // Re-enable the file buttons.
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }

    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.run_file_flow(window, cx, files::new_document);
    }

    fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        self.run_file_flow(window, cx, files::open);
    }

    fn close_file(&mut self, _: &CloseFile, window: &mut Window, cx: &mut Context<Self>) {
        self.run_file_flow(window, cx, |doc, window, cx| {
            files::close(doc, None, window, cx)
        });
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        self.run_file_flow(window, cx, |doc, window, cx| {
            files::save(doc, false, window, cx)
        });
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        self.run_file_flow(window, cx, |doc, window, cx| {
            files::save(doc, true, window, cx)
        });
    }

    fn new_project(&mut self, _: &NewProject, window: &mut Window, cx: &mut Context<Self>) {
        self.new_dialog
            .update(cx, |dialog, cx| dialog.open(NewKind::Project, window, cx));
    }

    fn new_file_from_template(
        &mut self,
        _: &NewFileFromTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_dialog
            .update(cx, |dialog, cx| dialog.open(NewKind::File, window, cx));
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.undo(cx));
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.redo(cx));
    }

    /// Starts the UI tour at its first step, in Design mode.
    pub fn start_tour(&mut self, cx: &mut Context<Self>) {
        self.show_welcome = false;
        self.tour_step(0, cx);
    }

    /// Shows tour step `step`, showing its view first; past the last step the tour ends.
    fn tour_step(&mut self, step: usize, cx: &mut Context<Self>) {
        if step >= crate::tour::STEPS.len() {
            self.tour = None;
        } else {
            if let Some(view) = crate::tour::view(step) {
                self.dock.update(cx, |dock, cx| dock.activate(view, cx));
            }
            self.tour = Some(step);
        }
        cx.notify();
    }

    /// The tour's overlay, once the part it points at has been drawn.
    fn tour_overlay(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let step = self.tour?;
        let target = match crate::tour::STEPS[step].target {
            crate::tour::Target::Toolbar => Some(self.toolbar_bounds.get()),
            crate::tour::Target::View(view) => self.dock.read(cx).view_bounds(view),
        }
        .filter(|b| b.size.width > gpui::px(0.));
        let Some(target) = target else {
            // Not drawn yet: the next frame has it.
            window.request_animation_frame();
            return None;
        };
        let last = step + 1 == crate::tour::STEPS.len();
        let controls = div()
            .flex()
            .gap_1()
            .justify_end()
            .child(
                small_button("tour-close", "Close", true)
                    .debug_selector(|| "tour-close".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tour = None;
                        cx.notify();
                    })),
            )
            .child(
                small_button("tour-back", "Back", step > 0)
                    .debug_selector(|| "tour-back".into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if step > 0 {
                            this.tour_step(step - 1, cx)
                        }
                    })),
            )
            .child(
                small_button("tour-next", if last { "Finish" } else { "Next" }, true)
                    .debug_selector(|| "tour-next".into())
                    .bg(theme::accent())
                    .on_click(cx.listener(move |this, _, _, cx| this.tour_step(step + 1, cx))),
            )
            .into_any_element();
        Some(
            gpui::deferred(crate::tour::overlay(
                step,
                target,
                window.viewport_size(),
                controls,
            ))
            .with_priority(3)
            .into_any_element(),
        )
    }

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.tour.take().is_some() {
            cx.notify();
            return;
        }
        if self.new_dialog.read(cx).is_open() {
            self.new_dialog
                .update(cx, |dialog, cx| dialog.close(window, cx));
            return;
        }
        if self.easing_editor.read(cx).is_open() {
            self.easing_editor.update(cx, |editor, cx| editor.close(cx));
            return;
        }
        if self.info.take().is_some() {
            cx.notify();
            return;
        }
        if self.annotation_editor.read(cx).is_open() {
            self.annotation_editor
                .update(cx, |editor, cx| editor.close(window, cx));
            return;
        }
        if self.list_model_editor.read(cx).is_open() {
            self.list_model_editor
                .update(cx, |editor, cx| editor.close(window, cx));
            return;
        }
        self.document.update(cx, |doc, cx| doc.cancel_gesture(cx));
    }

    /// Keeps views that only work while visible in step with the layout.
    fn layout_changed(&mut self, cx: &mut Context<Self>) {
        let shown = self.dock.read(cx).layout().is_shown(ViewId::Code);
        self.code.update(cx, |code, cx| code.set_visible(shown, cx));
        cx.notify();
    }

    fn jump_to_code(&mut self, _: &JumpToCode, window: &mut Window, cx: &mut Context<Self>) {
        self.dock
            .update(cx, |dock, cx| dock.activate(ViewId::Code, cx));
        self.layout_changed(cx);
        let primary = self.document.read(cx).selection().read(cx).primary();
        let id = primary.unwrap_or_else(|| self.document.read(cx).scene().root());
        self.code.update(cx, |code, cx| code.reveal(id, window, cx));
    }

    /// Shows where an issue is: its line in the Code view, or its item selected.
    fn reveal_issue(
        &mut self,
        item: Option<scene::ItemId>,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(line) = line {
            self.dock
                .update(cx, |dock, cx| dock.activate(ViewId::Code, cx));
            self.layout_changed(cx);
            self.code
                .update(cx, |code, cx| code.reveal_line(line, window, cx));
        } else if let Some(id) = item {
            let selection = self.document.read(cx).selection().clone();
            selection.update(cx, |s, cx| s.set(vec![id], cx));
        }
    }

    /// The documentation for what is in focus: the property under the pointer in
    /// Properties, the type name at the cursor in Code, the selected item's type, or
    /// else the manual.
    fn context_help_url(&self, window: &Window, cx: &App) -> String {
        let scene = self.document.read(cx).scene();
        if let Some((id, prop)) = self.properties.read(cx).hovered_property(cx) {
            if let Some(info) = scene.type_info(id) {
                return crate::help::property_url(info, prop);
            }
        }
        if let Some(word) = self.code.read(cx).word_at_cursor(window, cx) {
            if let Some(info) = scene.types().get(&word) {
                return crate::help::type_url(info.name, info.module);
            }
        }
        let primary = self.document.read(cx).selection().read(cx).primary();
        if let Some(info) = primary.and_then(|id| scene.type_info(id)) {
            return crate::help::type_url(info.name, info.module);
        }
        crate::help::MANUAL.to_string()
    }

    fn show_issues(&mut self, cx: &mut Context<Self>) {
        self.dock
            .update(cx, |dock, cx| dock.activate(ViewId::Issues, cx));
        self.layout_changed(cx);
    }

    /// Starts or stops recording frame times: the preview restarts with timing on (or
    /// off), starting if it was not running.
    fn toggle_recording(
        &mut self,
        _: &crate::actions::ToggleRecording,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = !crate::profiler::recording();
        crate::profiler::set_recording(on);
        if on {
            self.output.update(cx, |log, cx| log.clear_frames(cx));
            self.code.update(cx, |code, cx| code.commit_drafts(cx));
            let result = self.code.update(cx, |code, cx| code.restart_preview(cx));
            if let Err(err) = result {
                crate::profiler::set_recording(false);
                self.document
                    .update(cx, |doc, cx| doc.report_error(err, cx));
            }
        } else if self.code.read(cx).preview_on() {
            let _ = self.code.update(cx, |code, cx| code.restart_preview(cx));
        }
        // The Performance view shows whether it records.
        self.output.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Runs the open file with the debugger, or continues when it is paused (F5).
    fn start_debugging(
        &mut self,
        _: &crate::actions::StartDebugging,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            self.debugger.read(cx).state(),
            crate::debugger::RunState::Paused { .. }
        ) {
            self.debugger.update(cx, |d, cx| d.resume(None, cx));
            return;
        }
        if self.debugger.read(cx).is_active() {
            return;
        }
        self.code.update(cx, |code, cx| code.commit_drafts(cx));
        let (path, text) = {
            let doc = self.document.read(cx);
            (doc.path().map(|p| p.to_path_buf()), doc.scene().to_qml())
        };
        let result = self.debugger.update(cx, |d, cx| {
            d.start(
                crate::code::preview::system_runtime(),
                path.as_deref(),
                &text,
                cx,
            )
        });
        match result {
            Ok(()) => {
                self.dock
                    .update(cx, |dock, cx| dock.activate(ViewId::Debugger, cx));
                self.layout_changed(cx);
            }
            Err(err) => self
                .document
                .update(cx, |doc, cx| doc.report_error(err, cx)),
        }
    }

    fn toggle_simulated_data(
        &mut self,
        _: &ToggleSimulatedData,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.placeholders.update(cx, |store, cx| {
            let playing = store.is_playing();
            store.set_playing(!playing, cx);
        });
    }

    fn toggle_preview(&mut self, _: &TogglePreview, _: &mut Window, cx: &mut Context<Self>) {
        self.code.update(cx, |code, cx| code.commit_drafts(cx));
        let result = self.code.update(cx, |code, cx| code.toggle_preview(cx));
        if let Err(err) = result {
            self.document
                .update(cx, |doc, cx| doc.report_error(err, cx));
        }
        cx.notify();
    }

    /// Starts the project in the QML runtime from its saved files, or stops it.
    fn run_project(&mut self, cx: &mut Context<Self>) {
        if self.runner.is_running() {
            self.runner.stop();
            cx.notify();
            return;
        }
        let doc = self.document.read(cx);
        let Some(path) = doc.path().map(std::path::Path::to_path_buf) else {
            self.document.update(cx, |doc, cx| {
                doc.report_error("Save the file to run it.".to_string(), cx)
            });
            return;
        };
        let dirty = doc.is_dirty();
        let target = crate::run::target(&path);
        let sink = self.output.read(cx).sink();
        if dirty {
            self.output.update(cx, |log, cx| {
                log.push(
                    crate::output::Source::Editor,
                    false,
                    "Run uses the saved files: save to include the latest changes.",
                    cx,
                )
            });
        }
        if let Err(err) = self
            .runner
            .start(crate::code::preview::system_runtime(), &target, sink)
        {
            self.document
                .update(cx, |doc, cx| doc.report_error(err, cx));
        }
        cx.notify();
    }

    /// Shows `path`: switches to it if it is open, opens it otherwise.
    fn show_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let open = self.document.read(cx).open_files();
        match open
            .iter()
            .position(|f| f.path.as_deref() == Some(path.as_path()))
        {
            Some(index) => self.document.update(cx, |doc, cx| doc.switch_to(index, cx)),
            None if path.is_file() => {
                files::open_path(self.document.clone(), path, cx).detach();
            }
            None => self.visits.forget(&path),
        }
        cx.notify();
    }

    fn step_visits(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(path) = self.visits.step(by) {
            self.show_path(path, cx);
        }
    }

    fn next_file(&mut self, cx: &mut Context<Self>) {
        let open = self.document.read(cx).open_files();
        if open.len() < 2 {
            return;
        }
        let current = open.iter().position(|f| f.current).unwrap_or(0);
        let next = (current + 1) % open.len();
        self.document.update(cx, |doc, cx| doc.switch_to(next, cx));
    }

    /// The open-file switcher's list: every open file, the shown one marked.
    fn file_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.document.read(cx).open_files();
        div()
            .occlude()
            .absolute()
            .top(px(24.))
            .left_0()
            .min_w(px(200.))
            .flex()
            .flex_col()
            .py_1()
            .bg(theme::header_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_sm()
            .shadow_lg()
            .text_xs()
            .whitespace_nowrap()
            .children(open.into_iter().enumerate().map(|(index, file)| {
                let label = format!("{}{}", file.name, if file.dirty { " *" } else { "" });
                div()
                    .id(("open-file", index))
                    .debug_selector(move || format!("open-file-{index}"))
                    .px_3()
                    .py(px(2.))
                    .cursor_pointer()
                    .text_color(theme::text())
                    .when(file.current, |el| el.bg(theme::selection()))
                    .hover(|el| el.bg(theme::selection()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.file_menu = false;
                        this.document.update(cx, |doc, cx| doc.switch_to(index, cx));
                        cx.notify();
                    }))
            }))
    }

    fn delete_selection(&mut self, _: &DeleteSelection, _: &mut Window, cx: &mut Context<Self>) {
        commands::delete_selection(&self.document, cx);
    }

    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let file_label = format!(
            "{}{} ▾",
            doc.display_name(),
            if doc.is_dirty() { " *" } else { "" }
        );
        let can_undo = doc.undo_label().is_some();
        let can_redo = doc.redo_label().is_some();

        let add =
            |type_name: &'static str, cx: &mut Context<Self>| {
                small_button(
                    ("add", type_name.as_ptr() as usize),
                    format!("+ {type_name}"),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    commands::add_item(&this.document, type_name, cx)
                }))
            };

        // The editing context: base, or one of the document's states.
        let active = doc.active_state();
        let state_chip = |id: &'static str,
                          label: String,
                          state: Option<scene::StateId>,
                          cx: &mut Context<Self>| {
            small_button(
                gpui::SharedString::from(format!("state-{id}-{label}")),
                label,
                true,
            )
            .when(active == state, |chip| chip.bg(theme::selection()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.document
                    .update(cx, |doc, cx| doc.set_active_state(state, cx))
            }))
        };
        let state_list: Vec<_> = doc
            .scene()
            .states_in(doc.state_group())
            .map(|s| (s.id, s.name.clone()))
            .collect();
        let mut states = vec![state_chip("base", "Base".into(), None, cx).into_any_element()];
        for (id, name) in state_list {
            states.push(state_chip("named", name, Some(id), cx).into_any_element());
        }

        let file_idle = !self.file_busy.get();
        let running = self.runner.is_running();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(theme::TOOLBAR_HEIGHT)
            .px_2()
            .bg(theme::panel_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(
                small_button("welcome", "Welcome", true)
                    .when(self.show_welcome, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_welcome = !this.show_welcome;
                        cx.notify();
                    })),
            )
            .child(
                small_button("new", "New", file_idle).on_click(
                    cx.listener(|this, _, window, cx| this.new_file(&NewFile, window, cx)),
                ),
            )
            .child(
                small_button("open", "Open…", file_idle).on_click(
                    cx.listener(|this, _, window, cx| this.open_file(&OpenFile, window, cx)),
                ),
            )
            .child(
                small_button("save", "Save", file_idle)
                    .on_click(cx.listener(|this, _, window, cx| this.save(&Save, window, cx))),
            )
            .child(div().w(px(12.)))
            .child(
                small_button("nav-back", "◀", self.visits.back().is_some())
                    .debug_selector(|| "nav-back".into())
                    .on_click(cx.listener(|this, _, _, cx| this.step_visits(-1, cx))),
            )
            .child(
                small_button("nav-forward", "▶", self.visits.forward().is_some())
                    .debug_selector(|| "nav-forward".into())
                    .on_click(cx.listener(|this, _, _, cx| this.step_visits(1, cx))),
            )
            .child(
                div()
                    .relative()
                    .child(
                        small_button("file-switcher", file_label, true)
                            .debug_selector(|| "file-switcher".into())
                            .max_w(px(220.))
                            .overflow_hidden()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.file_menu = !this.file_menu;
                                cx.notify();
                            })),
                    )
                    .children(
                        self.file_menu
                            .then(|| gpui::deferred(self.file_menu(cx)).with_priority(1)),
                    ),
            )
            .child(
                small_button("close-file", "✕", file_idle)
                    .debug_selector(|| "close-file".into())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_file(&CloseFile, window, cx)),
                    ),
            )
            .child(div().w(px(12.)))
            .child(
                small_button("undo", "↶", can_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(&Undo, window, cx))),
            )
            .child(
                small_button("redo", "↷", can_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(&Redo, window, cx))),
            )
            .child(div().w(px(12.)))
            .child(add("Rectangle", cx))
            .child(add("Text", cx))
            .child(add("Image", cx))
            .child(div().w(px(12.)))
            .child(
                small_button(
                    "live-preview",
                    if self.code.read(cx).preview_on() {
                        "■ Stop preview"
                    } else {
                        "▶ Live preview"
                    },
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_preview(&TogglePreview, window, cx)
                })),
            )
            .child(
                small_button(
                    "run-project",
                    if running { "■ Stop run" } else { "▶ Run" },
                    true,
                )
                .debug_selector(|| "run-project".into())
                .on_click(cx.listener(|this, _, _, cx| this.run_project(cx))),
            )
            .child(div().flex_1())
            .child(DockHost::controls(&self.dock, cx))
            .child(div().w(px(12.)))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("State"),
            )
            .children(states)
    }

    /// The About box or the list of keyboard shortcuts.
    fn info_dialog(&self, info: Info, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::menu_bar::{menus, shortcut_text, Entry};
        let row = |what: String, keys: String| {
            div()
                .flex()
                .justify_between()
                .gap_6()
                .child(what)
                .child(div().text_color(theme::text_muted()).child(keys))
        };
        let body = match info {
            Info::About => div()
                .flex()
                .flex_col()
                .gap_2()
                .w(px(360.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Design Studio"),
                )
                .child("A Qt Design Studio-style editor for QML user interfaces, built with GPUI.")
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
                ),
            Info::Shortcuts => {
                let mut list = div()
                    .id("shortcuts")
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .w(px(440.))
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Keyboard Shortcuts"),
                    );
                for menu in menus() {
                    list = list.child(
                        div()
                            .pt_2()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(menu.name),
                    );
                    for entry in menu.entries {
                        if let Entry::Command {
                            label,
                            keys: Some(keys),
                            ..
                        } = entry
                        {
                            list = list.child(row(label.to_string(), shortcut_text(keys)));
                        }
                    }
                }
                let mut view = "";
                for (in_view, what, keys) in VIEW_SHORTCUTS {
                    if *in_view != view {
                        view = in_view;
                        list = list.child(
                            div()
                                .pt_2()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!("In {in_view}")),
                        );
                    }
                    list = list.child(row(what.to_string(), shortcut_text(keys)));
                }
                div().child(list)
            }
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(
                div()
                    .id("info-dialog")
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .bg(theme::panel_bg())
                    .border_1()
                    .border_color(theme::border())
                    .rounded_md()
                    .shadow_lg()
                    .text_xs()
                    .text_color(theme::text())
                    .child(body)
                    .child(div().flex().justify_end().child(
                        small_button("info-close", "Close", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.info = None;
                                cx.notify();
                            },
                        )),
                    )),
            )
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let (text, bg) = match (doc.last_error(), doc.undo_label()) {
            (Some(error), _) => (error.to_string(), gpui::red()),
            (None, Some(label)) => (format!("Ready  ·  Undo: {label}"), theme::accent()),
            (None, None) => ("Ready".to_string(), theme::accent()),
        };
        let info = format!(
            "{}{}{}  ·  {} items  ·  revision {}",
            doc.scene()
                .file_annotation()
                .status
                .map(|s| format!("Review: {}  ·  ", s.label()))
                .unwrap_or_default(),
            doc.display_name(),
            if doc.is_dirty() { " (modified)" } else { "" },
            doc.scene().item_count(),
            doc.scene().revision()
        );
        let (errors, warnings) = self.issues.read(cx).counts();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .h(theme::STATUS_BAR_HEIGHT)
            .px_2()
            .bg(bg)
            .text_xs()
            .text_color(gpui::white())
            .child(div().flex_1().min_w_0().overflow_hidden().child(text))
            .child(
                div()
                    .id("status-issues")
                    .flex_none()
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(gpui::black().opacity(0.2)))
                    .child(format!("✕ {errors}  ⚠ {warnings}"))
                    .on_click(cx.listener(|this, _, _, cx| this.show_issues(cx))),
            )
            .child(div().flex_none().child(info))
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = {
            let doc = self.document.read(cx);
            let dirty = if doc.is_dirty() { "*" } else { "" };
            format!("{}{dirty} - Design Studio", doc.display_name())
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }

        let settings = self.preferences.read(cx).settings();
        let show_menu_bar = settings.show_menu_bar;
        let rem = px(16. * settings.ui_scale);
        if window.rem_size() != rem {
            window.set_rem_size(rem);
        }

        let tour = self.tour_overlay(window, cx);
        let main = div().flex().flex_1().min_h_0().map(|main| {
            if self.show_welcome {
                main.child(self.welcome.clone())
            } else {
                main.child(self.dock.clone())
            }
        });

        div()
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::delete_selection))
            .on_action(cx.listener(|this, _: &crate::actions::CopyItems, _, cx| {
                crate::clipboard::copy(&this.document, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::actions::CutItems, _, cx| {
                crate::clipboard::cut(&this.document, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::actions::PasteItems, _, cx| {
                crate::clipboard::paste(&this.document, cx);
            }))
            .on_action(
                cx.listener(|this, _: &crate::actions::DuplicateItems, _, cx| {
                    crate::clipboard::duplicate(&this.document, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SelectAllItems, _, cx| {
                    crate::clipboard::select_all(&this.document, cx);
                }),
            )
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::close_file))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::new_file_from_template))
            .on_action(cx.listener(|this, _: &ShowWelcome, _, cx| {
                this.show_welcome = true;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &crate::actions::StartUiTour, _, cx| this.start_tour(cx)),
            )
            .on_action(cx.listener(|this, _: &ShowDesign, _, cx| {
                this.show_welcome = false;
                cx.notify();
            }))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::jump_to_code))
            .on_action(cx.listener(|this, _: &EditAnnotation, window, cx| {
                let primary = this.document.read(cx).selection().read(cx).primary();
                if let Some(id) = primary {
                    this.annotation_editor.update(cx, |editor, cx| {
                        editor.open(AnnotationTarget::Item(id), window, cx)
                    });
                }
            }))
            .on_action(
                cx.listener(|this, _: &crate::actions::ToggleMenuBar, _, cx| {
                    this.preferences.update(cx, |p, cx| {
                        p.update(cx, |s| s.show_menu_bar = !s.show_menu_bar)
                    });
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenPreferences, _, cx| {
                    this.preferences.update(cx, |p, cx| p.open(cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ContextHelp, window, cx| {
                    let url = this.context_help_url(window, cx);
                    this.output.update(cx, |log, cx| {
                        log.push(
                            crate::output::Source::Editor,
                            false,
                            format!("Help: {url}"),
                            cx,
                        )
                    });
                    cx.open_url(&url);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::GenerateBuildFiles, _, cx| {
                    this.generate_build_files(cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ImportDesign, window, cx| {
                    crate::files::import_design(
                        this.document.clone(),
                        this.output.clone(),
                        window,
                        cx,
                    )
                    .detach();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::CreateComponent, _, cx| {
                    crate::component_commands::create_component(&this.document, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::GoIntoComponent, _, cx| {
                    crate::component_commands::go_into_component(&this.document, cx).detach();
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::RunProject, _, cx| this.run_project(cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::GoBack, _, cx| this.step_visits(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::GoForward, _, cx| this.step_visits(1, cx)),
            )
            .on_action(cx.listener(|this, _: &crate::actions::NextFile, _, cx| this.next_file(cx)))
            .on_action(
                cx.listener(|this, _: &crate::actions::GoBackFromComponent, _, cx| {
                    crate::component_commands::go_back(&this.document, cx).detach();
                }),
            )
            .on_action(cx.listener(|_, _: &crate::actions::OpenManual, _, cx| {
                crate::menu_bar::open_manual(cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenShortcuts, _, cx| {
                    this.info = Some(Info::Shortcuts);
                    cx.notify();
                }),
            )
            .on_action(cx.listener(|this, _: &crate::actions::ShowAbout, _, cx| {
                this.info = Some(Info::About);
                cx.notify();
            }))
            // The zoom commands reach the canvas from anywhere, as the menu sends them.
            .on_action(
                cx.listener(|this, _: &crate::panels::canvas::ZoomIn, _, cx| {
                    this.canvas.update(cx, |c, cx| c.step_zoom(true, cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::panels::canvas::ZoomOut, _, cx| {
                    this.canvas.update(cx, |c, cx| c.step_zoom(false, cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::panels::canvas::ZoomFitAll, _, cx| {
                    this.canvas.update(cx, |c, cx| c.fit_all(cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::panels::canvas::ZoomFitSelection, _, cx| {
                    this.canvas.update(cx, |c, cx| c.fit_selection(cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::panels::canvas::ZoomActual, _, cx| {
                    this.canvas.update(cx, |c, cx| c.set_zoom(1., None, cx))
                }),
            )
            .on_action(cx.listener(|this, _: &EditListModel, window, cx| {
                let primary = this.document.read(cx).selection().read(cx).primary();
                if let Some(id) = primary {
                    this.list_model_editor
                        .update(cx, |editor, cx| editor.open(id, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &EditFileAnnotation, window, cx| {
                this.annotation_editor.update(cx, |editor, cx| {
                    editor.open(AnnotationTarget::File, window, cx)
                });
            }))
            .on_action(cx.listener(|this, _: &IsolateSelection, _, cx| {
                crate::navigator_commands::isolate_selection(&this.document, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowAll, _, cx| {
                crate::navigator_commands::show_all(&this.document, cx)
            }))
            .on_action(cx.listener(Self::toggle_preview))
            .on_action(cx.listener(Self::toggle_simulated_data))
            .on_action(cx.listener(Self::toggle_recording))
            .on_action(cx.listener(Self::start_debugging))
            .on_action(
                cx.listener(|this, _: &crate::actions::ContinueDebugging, _, cx| {
                    this.debugger.update(cx, |d, cx| d.resume(None, cx))
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::PauseDebugging, _, cx| {
                    this.debugger.update(cx, |d, _| d.pause())
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::StopDebugging, _, cx| {
                    this.debugger.update(cx, |d, cx| d.stop(cx))
                }),
            )
            .on_action(cx.listener(|this, _: &crate::actions::StepOver, _, cx| {
                this.debugger.update(cx, |d, cx| d.resume(Some("next"), cx))
            }))
            .on_action(cx.listener(|this, _: &crate::actions::StepInto, _, cx| {
                this.debugger.update(cx, |d, cx| d.resume(Some("in"), cx))
            }))
            .on_action(cx.listener(|this, _: &crate::actions::StepOut, _, cx| {
                this.debugger.update(cx, |d, cx| d.resume(Some("out"), cx))
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::app_bg())
            .when(show_menu_bar, |el| el.child(self.menu_bar.clone()))
            .child({
                let bounds = self.toolbar_bounds.clone();
                div().relative().child(self.toolbar(cx)).child(
                    gpui::canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
            })
            .child(main)
            .child(self.status_bar(cx))
            .when(self.easing_editor.read(cx).is_open(), |el| {
                el.child(self.easing_editor.clone())
            })
            .when(self.annotation_editor.read(cx).is_open(), |el| {
                el.child(self.annotation_editor.clone())
            })
            .when(self.list_model_editor.read(cx).is_open(), |el| {
                el.child(self.list_model_editor.clone())
            })
            .children(self.info.map(|info| self.info_dialog(info, cx)))
            .when(self.new_dialog.read(cx).is_open(), |el| {
                el.child(self.new_dialog.clone())
            })
            .when(self.preferences.read(cx).is_open(), |el| {
                el.child(self.preferences.clone())
            })
            .children(tour)
    }
}

/// A view's tab title, with a count where it helps, such as "States (3)".
fn view_title(view: ViewId, document: &Entity<Document>, cx: &App) -> SharedString {
    let scene = document.read(cx).scene();
    let count = match view {
        ViewId::States => Some(scene.states_in(document.read(cx).state_group()).count() + 1),
        ViewId::Transitions => Some(
            scene
                .transitions_in(document.read(cx).state_group())
                .count(),
        ),
        ViewId::Timeline => Some(scene.timelines().len()).filter(|n| *n > 0),
        ViewId::Connections => Some(scene.connections().len()).filter(|n| *n > 0),
        ViewId::OpenDocuments => Some(document.read(cx).open_files().len()).filter(|n| *n > 1),
        _ => None,
    };
    match count {
        Some(n) => format!("{} ({n})", view.title()).into(),
        None => view.title().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn the_file_switcher_and_back_and_forward_move_between_files(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("First.qml");
        let second = dir.path().join("Second.qml");
        for file in [&first, &second] {
            std::fs::write(
                file,
                "import QtQuick\n\nItem {\n    width: 100\n    height: 100\n}\n",
            )
            .unwrap();
        }
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(first.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |ws, _| ws.document.clone());
        cx.update(|_, cx| files::open_path(document.clone(), second.clone(), cx))
            .detach();
        cx.run_until_parked();
        let shown = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, _| doc.path().map(std::path::Path::to_path_buf))
        };
        assert_eq!(shown(cx).as_deref(), Some(second.as_path()));
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        // The switcher lists both files and shows the one picked.
        click("file-switcher", cx);
        assert!(cx.debug_bounds("open-file-1").is_some());
        click("open-file-0", cx);
        assert_eq!(shown(cx).as_deref(), Some(first.as_path()));
        assert!(cx.debug_bounds("open-file-0").is_none(), "the list closes");
        // Back returns to the second file, Forward to the first again.
        click("nav-back", cx);
        assert_eq!(shown(cx).as_deref(), Some(second.as_path()));
        click("nav-forward", cx);
        assert_eq!(shown(cx).as_deref(), Some(first.as_path()));
        // Ctrl+Tab cycles to the next open file.
        workspace.update(cx, |ws, cx| ws.next_file(cx));
        assert_eq!(shown(cx).as_deref(), Some(second.as_path()));
    }

    #[gpui::test]
    fn simulated_data_timers_run_from_the_canvas_header(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("content")).unwrap();
        std::fs::create_dir_all(root.join("imports/Data")).unwrap();
        std::fs::write(
            root.join("Demo.qmlproject"),
            "import QmlProject\n\nProject {\n    importPaths: [ \"imports\" ]\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("imports/Data/qmldir"),
            "module Data\nsingleton Values 1.0 Values.qml\n",
        )
        .unwrap();
        std::fs::write(
            root.join("imports/Data/simulation.js"),
            "function speedTimer() {\n    Values.speed = (Values.speed + 1) % 200\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("imports/Data/Values.qml"),
            "pragma Singleton\nimport QtQuick\nimport \"simulation.js\" as JS\n\nQtObject {\n    id: values\n    property real speed: 0\n    property string label: speed + \" km/h\"\n    property Timer speedTimer: Timer {\n        running: true\n        repeat: true\n        interval: 10\n        onTriggered: JS.speedTimer()\n    }\n}\n",
        )
        .unwrap();
        let file = root.join("content/Screen01.ui.qml");
        std::fs::write(
            &file,
            "import QtQuick\nimport Data\n\nRectangle {\n    width: 400\n    height: 300\n\n    Text {\n        id: readout\n        text: Values.label\n    }\n}\n",
        )
        .unwrap();
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |ws, _| ws.document.clone());
        let readout = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, _| {
                let scene = doc.scene();
                let id = scene.find_by_name("readout").unwrap().id;
                scene::Evaluator::new(scene, None).text(id, "text").unwrap()
            })
        };
        assert_eq!(readout(cx), "0 km/h");
        // Paused, the clock does not move the values.
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        assert_eq!(readout(cx), "0 km/h");
        let at = cx.debug_bounds("canvas-simulate").unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(workspace.read_with(cx, |ws, cx| ws.placeholders.read(cx).is_playing()));
        // Three frames of 33 ms: the 10 ms timer fires 9 times.
        for _ in 0..3 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(33));
            cx.run_until_parked();
        }
        assert_eq!(readout(cx), "9 km/h");
        // The menu command pauses it again.
        workspace.update_in(cx, |ws, window, cx| {
            ws.toggle_simulated_data(&ToggleSimulatedData, window, cx)
        });
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.run_until_parked();
        assert_eq!(readout(cx), "9 km/h");
    }

    #[gpui::test]
    fn figma_token_files_import_into_the_design_tokens_view(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("content")).unwrap();
        std::fs::write(
            root.join("Demo.qmlproject"),
            "import QmlProject\n\nProject {\n}\n",
        )
        .unwrap();
        let file = root.join("content/Screen01.ui.qml");
        std::fs::write(
            &file,
            "import QtQuick\nimport Generated.DesignSystem\n\nRectangle {\n    id: card\n    width: 400\n    height: 300\n    color: Theme.colors.color_bg\n}\n",
        )
        .unwrap();
        let light = root.join("Theme.Light.tokens.json");
        let dark = root.join("Theme.Dark.tokens.json");
        std::fs::write(
            &light,
            r##"{"color": {"$type": "color", "bg": {"$value": "#336699"}}}"##,
        )
        .unwrap();
        std::fs::write(
            &dark,
            r##"{"color": {"$type": "color", "bg": {"$value": "#112233"}}}"##,
        )
        .unwrap();
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |ws, _| ws.document.clone());
        let store = cx.new(|cx| crate::design_tokens::TokenStore::new(document.clone(), cx));
        let view = cx.new(|cx| TokensView::new(store.clone(), document.clone(), cx));
        view.update(cx, |view, cx| {
            view.import(&[light.clone(), dark.clone()], cx)
        });
        cx.run_until_parked();
        let color = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, _| {
                let scene = doc.scene();
                scene::Evaluator::new(scene, None).color(scene.root(), "color")
            })
        };
        assert_eq!(color(cx), Some(scene::Rgba::rgb(0x336699)));
        store.read_with(cx, |store, _| {
            let c = &store.set().collections[0];
            assert_eq!(c.name, "Theme");
            assert_eq!(c.modes, ["Light", "Dark"]);
        });
        // Saved with the project, and switching the mode switches the design.
        assert!(crate::design_tokens::TokenSet::file(root).exists());
        store.update(cx, |store, cx| {
            store.edit(cx, |set| set.collections[0].active = 1)
        });
        cx.run_until_parked();
        assert_eq!(color(cx), Some(scene::Rgba::rgb(0x112233)));
    }

    #[gpui::test]
    fn welcome_offers_tutorials_news_and_the_ui_tour(cx: &mut TestAppContext) {
        cx.update(crate::actions::bind_keys);
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        workspace.update(cx, |ws, cx| {
            ws.show_welcome = true;
            cx.notify();
        });
        cx.run_until_parked();
        // News arrives from the feed.
        let welcome = workspace.read_with(cx, |ws, _| ws.welcome.clone());
        welcome.update(cx, |w, cx| {
            w.set_news(
                Ok(vec![crate::news::NewsItem {
                    title: "Qt Design Studio 4.8 released".into(),
                    link: "https://www.qt.io/blog/x".into(),
                    date: "Thu, 10 Dec 2026 14:23:36 GMT".into(),
                }]),
                cx,
            )
        });
        welcome.read_with(cx, |w, _| {
            assert_eq!(w.news().items.len(), 1);
            assert!(!w.news().loading);
        });
        welcome.update(cx, |w, cx| w.set_news(Err("offline".into()), cx));
        welcome.read_with(cx, |w, _| {
            assert_eq!(w.news().items.len(), 1, "the last news stays");
            assert_eq!(w.news().error.as_deref(), Some("offline"));
        });

        // The tour leaves Welcome and points at the toolbar first.
        workspace.update(cx, |ws, cx| ws.start_tour(cx));
        cx.run_until_parked();
        assert!(!workspace.read_with(cx, |ws, _| ws.show_welcome));
        assert!(cx.debug_bounds("ui-tour").is_some());
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        click("tour-next", cx);
        assert_eq!(workspace.read_with(cx, |ws, _| ws.tour), Some(1));
        click("tour-back", cx);
        assert_eq!(workspace.read_with(cx, |ws, _| ws.tour), Some(0));
        // Each step shows its view, so the tour can point at it.
        for step in 1..crate::tour::STEPS.len() {
            workspace.update(cx, |ws, cx| ws.tour_step(step, cx));
            cx.run_until_parked();
            let view = crate::tour::view(step).unwrap();
            let shown = workspace.read_with(cx, |ws, cx| ws.dock.read(cx).view_bounds(view));
            assert!(shown.is_some(), "step {step}: {view:?} is not shown");
        }
        // Finish ends it; so does Escape.
        workspace.update(cx, |ws, cx| ws.tour_step(crate::tour::STEPS.len(), cx));
        assert!(workspace.read_with(cx, |ws, _| ws.tour.is_none()));
        workspace.update(cx, |ws, cx| ws.start_tour(cx));
        cx.run_until_parked();
        workspace.update_in(cx, |ws, window, cx| ws.cancel(&Cancel, window, cx));
        assert!(workspace.read_with(cx, |ws, _| ws.tour.is_none()));
    }

    #[gpui::test]
    fn copy_paste_duplicate_select_all_and_nudge_by_keyboard(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Main.qml");
        std::fs::write(
            &file,
            "import QtQuick\n\nItem {\n    width: 400\n    height: 300\n\n    Rectangle {\n        id: card\n        x: 10\n        y: 20\n        width: 50\n        height: 50\n    }\n\n    Rectangle {\n        id: other\n        x: 100\n        width: 20\n        height: 20\n    }\n}\n",
        )
        .unwrap();
        cx.update(crate::actions::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(file.clone()), window, cx));
        cx.run_until_parked();
        let document = workspace.read_with(cx, |ws, _| ws.document.clone());
        let names = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, _| {
                let scene = doc.scene();
                scene
                    .item(scene.root())
                    .unwrap()
                    .children
                    .iter()
                    .map(|id| scene.item(*id).unwrap().name.clone())
                    .collect::<Vec<_>>()
            })
        };
        let selected = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, cx| {
                let scene = doc.scene();
                doc.selection()
                    .read(cx)
                    .items()
                    .iter()
                    .map(|id| scene.item(*id).unwrap().name.clone())
                    .collect::<Vec<_>>()
            })
        };
        let card = document.read_with(cx, |doc, _| doc.scene().find_by_name("card").unwrap().id);
        document.update(cx, |doc, cx| {
            doc.selection().update(cx, |s, cx| s.select(card, cx));
        });
        let canvas = workspace.read_with(cx, |ws, _| ws.canvas.clone());
        canvas.update_in(cx, |canvas, window, cx| canvas.focus(window, cx));
        // Copy, then paste: the copy lands after the original, renamed, and is selected.
        cx.simulate_keystrokes("ctrl-c");
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert!(copied.unwrap().contains("id: card"));
        cx.simulate_keystrokes("ctrl-v");
        assert_eq!(names(cx), ["card", "card1", "other"]);
        assert_eq!(selected(cx), ["card1"]);
        // Duplicate copies in place without the clipboard.
        cx.simulate_keystrokes("ctrl-d");
        assert_eq!(names(cx), ["card", "card1", "card2", "other"]);
        // Select All takes the siblings; Cut removes them all and Paste brings them back.
        cx.simulate_keystrokes("ctrl-a");
        assert_eq!(selected(cx), ["card", "card1", "card2", "other"]);
        cx.simulate_keystrokes("ctrl-x");
        assert!(names(cx).is_empty());
        cx.simulate_keystrokes("ctrl-v");
        assert_eq!(names(cx), ["card", "card1", "card2", "other"]);
        // One undo removes the whole paste.
        cx.simulate_keystrokes("ctrl-z");
        assert!(names(cx).is_empty());
        cx.simulate_keystrokes("ctrl-z");
        assert_eq!(names(cx).len(), 4);
        // Arrow keys move the selection: one unit, ten with Shift, one undo step each.
        let card = document.read_with(cx, |doc, _| doc.scene().find_by_name("card").unwrap().id);
        document.update(cx, |doc, cx| {
            doc.selection().update(cx, |s, cx| s.select(card, cx));
        });
        let at = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |doc, _| {
                (doc.resolve(card, "x"), doc.resolve(card, "y"))
            })
        };
        cx.update(|_, cx| crate::clipboard::nudge(&document, 1., 0., cx));
        cx.update(|_, cx| crate::clipboard::nudge(&document, 0., -10., cx));
        assert_eq!(
            at(cx),
            (
                Some(scene::PropValue::Number(11.)),
                Some(scene::PropValue::Number(10.))
            )
        );
        cx.simulate_keystrokes("shift-right");
        assert_eq!(at(cx).0, Some(scene::PropValue::Number(21.)));
    }

    #[gpui::test]
    fn jump_to_code_shows_the_code_view(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        cx.run_until_parked();
        workspace.update_in(cx, |ws, window, cx| {
            assert!(!ws.dock.read(cx).layout().is_shown(ViewId::Code));
            ws.jump_to_code(&JumpToCode, window, cx);
            assert!(ws.dock.read(cx).layout().is_shown(ViewId::Code));
            assert!(!ws.code.read(cx).has_unapplied_edits(cx));
        });
    }

    #[gpui::test]
    fn messages_reach_the_output_and_issues_reveal_their_place(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        cx.run_until_parked();
        workspace.update_in(cx, |ws, _, cx| {
            ws.document
                .update(cx, |doc, cx| doc.report_error("Bad value", cx));
        });
        cx.run_until_parked();
        workspace.update_in(cx, |ws, window, cx| {
            let lines = ws.output.read(cx).lines();
            assert_eq!(lines.back().map(|l| l.text.as_str()), Some("Bad value"));
            assert_eq!(ws.issues.read(cx).issues(), &[]);
            ws.reveal_issue(None, Some(2), window, cx);
            assert!(ws.dock.read(cx).layout().is_shown(ViewId::Code));
            let root = ws.document.read(cx).scene().root();
            ws.reveal_issue(Some(root), None, window, cx);
            let selection = ws.document.read(cx).selection().read(cx).primary();
            assert_eq!(selection, Some(root));
        });
    }

    #[gpui::test]
    fn context_help_follows_the_selection(cx: &mut TestAppContext) {
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(None, window, cx));
        cx.run_until_parked();
        workspace.update_in(cx, |ws, window, cx| {
            assert_eq!(ws.context_help_url(window, cx), crate::help::MANUAL);
            let root = ws.document.read(cx).scene().root();
            let selection = ws.document.read(cx).selection().clone();
            selection.update(cx, |s, cx| s.set(vec![root], cx));
            let ty = ws
                .document
                .read(cx)
                .scene()
                .item(root)
                .unwrap()
                .type_name
                .to_lowercase();
            assert!(ws
                .context_help_url(window, cx)
                .ends_with(&format!("qml-qtquick-{ty}.html")));
        });
    }

    #[gpui::test]
    fn the_ai_assistant_edits_project_files_and_reverts_them(cx: &mut TestAppContext) {
        use crate::assistant::{Entry, Scripted, Transport};
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("Demo.qmlproject"),
            "import QmlProject\n\nProject {}\n",
        )
        .unwrap();
        let main = root.join("Main.qml");
        let original = "import QtQuick\n\nRectangle {\n    width: 200\n    height: 100\n    color: \"white\"\n}\n";
        std::fs::write(&main, original).unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(main.clone()), window, cx));
        cx.run_until_parked();
        let (document, assistant, dock) = workspace.read_with(cx, |ws, _| {
            (ws.document.clone(), ws.assistant.clone(), ws.dock.clone())
        });

        let blue = "import QtQuick\n\nRectangle {\n    width: 200\n    height: 100\n    color: \"blue\"\n    Card {}\n}\n";
        let transport = Scripted::new(vec![
            Ok(json!({"stop_reason": "tool_use", "content": [
                {"type": "text", "text": "I'll add a card."},
                {"type": "tool_use", "id": "a", "name": "list_files", "input": {}},
                {"type": "tool_use", "id": "b", "name": "write_file",
                 "input": {"path": "Broken.qml", "content": "Rectangle {"}}
            ]})),
            Ok(json!({"stop_reason": "tool_use", "content": [
                {"type": "tool_use", "id": "c", "name": "write_file",
                 "input": {"path": "Card.qml", "content": "import QtQuick\n\nRectangle {\n    width: 50\n    height: 50\n}\n"}},
                {"type": "tool_use", "id": "d", "name": "write_file",
                 "input": {"path": "Main.qml", "content": blue}}
            ]})),
            Ok(json!({"stop_reason": "end_turn", "content": [
                {"type": "text", "text": "Made it blue and added a Card."}
            ]})),
        ]);
        let factory_transport = transport.clone();
        assistant.update(cx, |view, _| {
            view.set_transport(
                std::sync::Arc::new(move |_| {
                    factory_transport.clone() as std::sync::Arc<dyn Transport>
                }),
                "sk-test",
            )
        });
        assistant.update(cx, |view, cx| {
            view.send("Make it blue with a card".into(), cx)
        });
        cx.run_until_parked();

        let requests = transport.requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["model"], "claude-opus-5-5");
        assert!(requests[0]["system"].as_str().unwrap().contains("Main.qml"));
        // The broken file was refused and Claude was told why.
        let results = &requests[1]["messages"][2]["content"];
        assert!(results[0]["content"].as_str().unwrap().contains("Main.qml"));
        assert_eq!(results[1]["is_error"], true);
        assert!(!root.join("Broken.qml").exists());

        assert!(root.join("Card.qml").exists());
        let qml = document.read_with(cx, |doc, _| doc.scene().to_qml());
        assert!(qml.contains("\"blue\""), "{qml}");
        assert!(document.read_with(cx, |doc, _| doc.is_dirty()));
        assistant.read_with(cx, |view, _| {
            assert!(!view.is_running());
            assert!(matches!(view.entries().last(), Some(Entry::Claude(t)) if t.contains("blue")));
        });

        // Revert Changes puts both files back.
        dock.update(cx, |dock, cx| dock.activate(ViewId::Assistant, cx));
        cx.run_until_parked();
        let at = cx
            .debug_bounds("assistant-revert")
            .expect("revert button")
            .center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!root.join("Card.qml").exists());
        let qml = document.read_with(cx, |doc, _| doc.scene().to_qml());
        assert!(qml.contains("\"white\""), "{qml}");
        assert!(cx.debug_bounds("assistant-revert").is_none());
    }

    #[gpui::test]
    fn the_ai_assistant_reports_api_errors_and_can_be_stopped(cx: &mut TestAppContext) {
        use crate::assistant::{Entry, Scripted, Transport};

        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("Main.qml");
        std::fs::write(&main, "import QtQuick\n\nItem {}\n").unwrap();
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(main.clone()), window, cx));
        cx.run_until_parked();
        let assistant = workspace.read_with(cx, |ws, _| ws.assistant.clone());
        let transport = Scripted::new(vec![Err("API error 400: bad request".into())]);
        assistant.update(cx, |view, _| {
            view.set_transport(
                std::sync::Arc::new(move |_| transport.clone() as std::sync::Arc<dyn Transport>),
                "sk-test",
            )
        });
        assistant.update(cx, |view, cx| view.send("hello".into(), cx));
        cx.run_until_parked();
        assistant.read_with(cx, |view, _| {
            assert!(!view.is_running());
            assert!(matches!(view.entries().last(), Some(Entry::Error(e)) if e.contains("400")));
        });
        // Stopping before the response arrives ends the run.
        assistant.update(cx, |view, cx| {
            view.send("again".into(), cx);
            assert!(view.is_running());
            view.stop(cx);
            assert!(!view.is_running());
        });
    }

    #[gpui::test]
    fn the_effect_composer_saves_an_effect_and_applies_it(cx: &mut TestAppContext) {
        use crate::effect_composer::NodeKind;

        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("Main.qml");
        std::fs::write(
            &main,
            "import QtQuick\n\nRectangle {\n    width: 300\n    height: 200\n\n    Rectangle {\n        id: card\n        x: 50\n        y: 50\n        width: 100\n        height: 60\n        color: \"#41cd52\"\n    }\n}\n",
        )
        .unwrap();
        cx.update(crate::text_field::bind_keys);
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::new(Some(main.clone()), window, cx));
        cx.run_until_parked();
        let (document, composer, dock) = workspace.read_with(cx, |ws, _| {
            (
                ws.document.clone(),
                ws.effect_composer.clone(),
                ws.dock.clone(),
            )
        });
        dock.update(cx, |dock, cx| dock.activate(ViewId::EffectComposer, cx));
        cx.run_until_parked();
        let click = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("no {selector}"))
                .center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        // Glow, then Colorize, from the library; the stack keeps MultiEffect's order.
        click("effect-add-2", cx);
        click("effect-add-3", cx);
        composer.read_with(cx, |view, _| {
            let kinds: Vec<NodeKind> = view.composition().nodes.iter().map(|n| n.kind).collect();
            assert_eq!(kinds, vec![NodeKind::Colorize, NodeKind::Shadow]);
        });
        // Dragging a slider sets the value.
        let slider = cx
            .debug_bounds("effect-slider-colorization")
            .expect("slider");
        let at = gpui::point(
            slider.origin.x + slider.size.width * 0.25,
            slider.center().y,
        );
        cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        let amount = composer.read_with(cx, |view, _| {
            view.composition().nodes[0].number("colorization")
        });
        assert!((amount - 0.25).abs() < 0.03, "{amount}");

        // Saving needs a name.
        click("effect-save", cx);
        assert!(!dir.path().join("Glow.qml").exists());
        composer.update(cx, |view, cx| {
            view.name_field()
                .update(cx, |field, cx| field.set_text("CardGlow", cx))
        });
        // Apply saves the effect next to the file and puts it over the selected item.
        let card = document.read_with(cx, |doc, _| {
            doc.scene().items().find(|i| i.name == "card").unwrap().id
        });
        document.update(cx, |doc, cx| {
            doc.selection().update(cx, |s, cx| s.select(card, cx))
        });
        cx.run_until_parked();
        click("effect-apply", cx);
        let file = std::fs::read_to_string(dir.path().join("CardGlow.qml")).unwrap();
        assert!(
            file.contains("MultiEffect {") && file.contains("shadowEnabled: true"),
            "{file}"
        );
        let qml = document.read_with(cx, |doc, _| doc.scene().to_qml());
        assert!(qml.contains("CardGlow {"), "{qml}");
        assert!(qml.contains("source: card"), "{qml}");
        assert!(qml.contains("visible: false"), "{qml}");
        document.read_with(cx, |doc, _| {
            let info = doc.scene().types().get("CardGlow").expect("registered");
            assert!(scene::multi_effect::is_effect_type(info));
        });

        // Switching a node off and saving keeps it in the file, off; opening reads it back.
        click("effect-node-toggle-0", cx);
        click("effect-save", cx);
        let file = std::fs::read_to_string(dir.path().join("CardGlow.qml")).unwrap();
        assert!(file.contains("// off: colorization:"), "{file}");
        click("effect-new", cx);
        assert!(composer.read_with(cx, |view, _| view.composition().nodes.is_empty()));
        click("effect-open-0", cx);
        composer.read_with(cx, |view, _| {
            let nodes = &view.composition().nodes;
            assert_eq!(nodes.len(), 2);
            assert!(!nodes[0].enabled && nodes[1].enabled);
        });
    }
}
