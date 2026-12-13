//! The root view: toolbar on top, the panels in the middle (the Components and Assets
//! library above the Navigator on the left), status bar at the bottom.
//!
//! The workspace creates the shared `Document` and `Selection` entities and hands each
//! panel a handle. It handles the editor-wide actions, such as undo and redo, and new,
//! open and save.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Task,
    Window,
};
use scene::sample;

use crate::actions::{
    Cancel, DeleteSelection, JumpToCode, NewFile, OpenFile, Redo, Save, SaveAs, TogglePreview, Undo,
};
use crate::code::view::CodeView;
use crate::commands;
use crate::document::Document;
use crate::easing_editor::EasingEditor;
use crate::files;
use crate::panels::{
    assets::AssetsView, canvas::Canvas, components::Components, connections::ConnectionsView,
    curves::CurvesView, navigator::Navigator, properties::Properties, small_button,
    states::StatesView, timeline::Timeline, transitions::TransitionsView,
};
use crate::selection::Selection;
use crate::theme;

/// The library above the navigator, as in Qt Design Studio: Components or Assets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryTab {
    Components,
    Assets,
}

/// What the middle of the window shows: the canvas, the code, or both side by side.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CenterMode {
    Design,
    Code,
    Split,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    States,
    Transitions,
    Timeline,
    Curves,
    Connections,
}

pub struct Workspace {
    document: Entity<Document>,
    focus_handle: FocusHandle,
    components: Entity<Components>,
    navigator: Entity<Navigator>,
    assets: Entity<AssetsView>,
    canvas: Entity<Canvas>,
    properties: Entity<Properties>,
    timeline: Entity<Timeline>,
    curves: Entity<CurvesView>,
    easing_editor: Entity<EasingEditor>,
    states: Entity<StatesView>,
    transitions: Entity<TransitionsView>,
    /// Which view the dock below the canvas shows.
    bottom_tab: BottomTab,
    library_tab: LibraryTab,
    connections: Entity<ConnectionsView>,
    code: Entity<CodeView>,
    center: CenterMode,
    /// Set while a new, open or save flow is waiting on a dialog or the disk, so pressing
    /// the shortcut again does not stack a second dialog on top.
    file_busy: Rc<Cell<bool>>,
    /// The window title last set, to avoid setting it on every frame.
    window_title: String,
}

impl Workspace {
    /// Opens `path` if given; otherwise starts with the sample scene.
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selection = cx.new(|_| Selection::default());
        let document = cx.new(|_| Document::new(sample::screen01(), selection.clone()));
        let properties = cx.new(|cx| Properties::new(document.clone(), selection.clone(), cx));
        let states = cx.new(|cx| StatesView::new(document.clone(), cx));
        let easing_editor = cx.new(|_| EasingEditor::new(document.clone()));
        let timeline = cx.new(|cx| Timeline::new(document.clone(), easing_editor.clone(), cx));
        let curves = cx.new(|cx| CurvesView::new(document.clone(), easing_editor.clone(), cx));
        let transitions =
            cx.new(|cx| TransitionsView::new(document.clone(), easing_editor.clone(), cx));
        let connections =
            cx.new(|cx| ConnectionsView::new(document.clone(), selection.clone(), cx));
        let code = cx.new(|cx| CodeView::new(document.clone(), window, cx));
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
                if !document.read(cx).is_dirty() {
                    return true;
                }
                let confirm = files::confirm_discard(document.clone(), window, cx);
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

        Self {
            focus_handle: cx.focus_handle(),
            components: cx.new(|cx| Components::new(document.clone(), window, cx)),
            navigator: cx.new(|cx| Navigator::new(document.clone(), selection.clone(), cx)),
            assets: cx.new(|cx| AssetsView::new(document.clone(), cx)),
            canvas: cx.new(|cx| Canvas::new(document.clone(), selection.clone(), cx)),
            properties,
            timeline,
            curves,
            easing_editor,
            states,
            transitions,
            bottom_tab: BottomTab::States,
            library_tab: LibraryTab::Components,
            connections,
            code,
            center: CenterMode::Design,
            document,
            file_busy: Rc::new(Cell::new(false)),
            window_title: String::new(),
        }
    }

    #[cfg(test)]
    pub fn document(&self) -> &Entity<Document> {
        &self.document
    }

    #[cfg(test)]
    pub fn components(&self) -> &Entity<Components> {
        &self.components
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

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.undo(cx));
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| doc.redo(cx));
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        if self.easing_editor.read(cx).is_open() {
            self.easing_editor.update(cx, |editor, cx| editor.close(cx));
            return;
        }
        self.document.update(cx, |doc, cx| doc.cancel_gesture(cx));
    }

    fn set_center(&mut self, mode: CenterMode, cx: &mut Context<Self>) {
        self.center = mode;
        let visible = mode != CenterMode::Design;
        self.code
            .update(cx, |code, cx| code.set_visible(visible, cx));
        cx.notify();
    }

    fn jump_to_code(&mut self, _: &JumpToCode, window: &mut Window, cx: &mut Context<Self>) {
        if self.center == CenterMode::Design {
            self.set_center(CenterMode::Code, cx);
        }
        let primary = self.document.read(cx).selection().read(cx).primary();
        let id = primary.unwrap_or_else(|| self.document.read(cx).scene().root());
        self.code.update(cx, |code, cx| code.reveal(id, window, cx));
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

    /// The Design, Code and Split switch above the canvas.
    fn center_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab =
            |id: &'static str, label: &'static str, mode: CenterMode, cx: &mut Context<Self>| {
                let active = self.center == mode;
                div()
                    .id(id)
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .when(active, |t| t.bg(theme::panel_bg()))
                    .hover(|s| s.text_color(theme::text()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_center(mode, cx)))
            };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::PANEL_HEADER_HEIGHT)
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(tab("center-design", "Design", CenterMode::Design, cx))
            .child(tab("center-code", "Code", CenterMode::Code, cx))
            .child(tab("center-split", "Split", CenterMode::Split, cx))
    }

    fn delete_selection(&mut self, _: &DeleteSelection, _: &mut Window, cx: &mut Context<Self>) {
        commands::delete_selection(&self.document, cx);
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let can_undo = doc.undo_label().is_some();
        let can_redo = doc.redo_label().is_some();
        let has_selection = doc.selection().read(cx).primary().is_some();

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
            .states()
            .iter()
            .map(|s| (s.id, s.name.clone()))
            .collect();
        let mut states = vec![state_chip("base", "Base".into(), None, cx).into_any_element()];
        for (id, name) in state_list {
            states.push(state_chip("named", name, Some(id), cx).into_any_element());
        }

        let file_idle = !self.file_busy.get();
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
                small_button("undo", "↶ Undo", can_undo)
                    .on_click(cx.listener(|this, _, window, cx| this.undo(&Undo, window, cx))),
            )
            .child(
                small_button("redo", "↷ Redo", can_redo)
                    .on_click(cx.listener(|this, _, window, cx| this.redo(&Redo, window, cx))),
            )
            .child(div().w(px(12.)))
            .child(add("Rectangle", cx))
            .child(add("Text", cx))
            .child(add("Image", cx))
            .child(small_button("delete", "Delete", has_selection).on_click(
                cx.listener(|this, _, _, cx| commands::delete_selection(&this.document, cx)),
            ))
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
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("State"),
            )
            .children(states)
    }

    /// The tabs that pick the library shown above the navigator.
    fn library_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab =
            |id: &'static str, label: &'static str, tab: LibraryTab, cx: &mut Context<Self>| {
                let active = self.library_tab == tab;
                div()
                    .id(id)
                    .h_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .when(active, |t| t.bg(theme::panel_bg()))
                    .hover(|s| s.text_color(theme::text()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.library_tab = tab;
                        cx.notify();
                    }))
            };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::PANEL_HEADER_HEIGHT)
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(tab(
                "tab-components",
                "Components",
                LibraryTab::Components,
                cx,
            ))
            .child(tab("tab-assets", "Assets", LibraryTab::Assets, cx))
    }

    /// The dock below the canvas: States, Transitions and Timeline as tabs.
    fn bottom_dock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.document.read(cx);
        let tab = |id: &'static str, label: String, tab: BottomTab, cx: &mut Context<Self>| {
            let active = self.bottom_tab == tab;
            div()
                .id(id)
                .h_full()
                .px_3()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_color(if active {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .when(active, |t| t.bg(theme::panel_bg()))
                .hover(|s| s.text_color(theme::text()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bottom_tab = tab;
                    cx.notify();
                }))
        };
        let states_label = format!("States ({})", doc.scene().states().len() + 1);
        let timeline_label = match doc.scene().timelines().len() {
            0 => "Timeline".to_string(),
            n => format!("Timeline ({n})"),
        };
        let connections_label = match doc.scene().connections().len() {
            0 => "Connections".to_string(),
            n => format!("Connections ({n})"),
        };
        let transitions_label = format!("Transitions ({})", doc.scene().transitions().len());
        let editing = match doc.active_state().and_then(|s| doc.scene().state(s)) {
            Some(state) => format!("Editing state \"{}\"", state.name),
            None => "Editing base state".into(),
        };
        let strip = div()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::PANEL_HEADER_HEIGHT)
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(tab("tab-states", states_label, BottomTab::States, cx))
            .child(tab(
                "tab-transitions",
                transitions_label,
                BottomTab::Transitions,
                cx,
            ))
            .child(tab("tab-timeline", timeline_label, BottomTab::Timeline, cx))
            .child(tab("tab-curves", "Curves".into(), BottomTab::Curves, cx))
            .child(tab(
                "tab-connections",
                connections_label,
                BottomTab::Connections,
                cx,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .px_2()
                    .text_color(theme::text_muted())
                    .font_weight(gpui::FontWeight::NORMAL)
                    .child(editing),
            );
        let body = match self.bottom_tab {
            BottomTab::States => self.states.clone().into_any_element(),
            BottomTab::Transitions => self.transitions.clone().into_any_element(),
            BottomTab::Timeline => self.timeline.clone().into_any_element(),
            BottomTab::Curves => self.curves.clone().into_any_element(),
            BottomTab::Connections => self.connections.clone().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(strip)
            .child(div().flex_1().min_h_0().child(body))
    }

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let doc = self.document.read(cx);
        let (text, bg) = match (doc.last_error(), doc.undo_label()) {
            (Some(error), _) => (error.to_string(), gpui::red()),
            (None, Some(label)) => (format!("Ready  ·  Undo: {label}"), theme::accent()),
            (None, None) => ("Ready".to_string(), theme::accent()),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(theme::STATUS_BAR_HEIGHT)
            .px_2()
            .bg(bg)
            .text_xs()
            .text_color(gpui::white())
            .child(text)
            .child(format!(
                "{}{}  ·  {} items  ·  revision {}",
                doc.display_name(),
                if doc.is_dirty() { " (modified)" } else { "" },
                doc.scene().item_count(),
                doc.scene().revision()
            ))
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

        let center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.center_strip(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.center != CenterMode::Code, |el| {
                        el.child(div().flex_1().min_w_0().child(self.canvas.clone()))
                    })
                    .when(self.center != CenterMode::Design, |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .border_l_1()
                                .border_color(theme::border())
                                .child(self.code.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .h(theme::TIMELINE_HEIGHT)
                    .flex_none()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(self.bottom_dock(cx)),
            );

        let main = div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .w(theme::NAVIGATOR_WIDTH)
                    .flex_none()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(theme::border())
                    .child(self.library_tabs(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .border_b_1()
                            .border_color(theme::border())
                            .map(|pane| match self.library_tab {
                                LibraryTab::Components => pane.child(self.components.clone()),
                                LibraryTab::Assets => pane.child(self.assets.clone()),
                            }),
                    )
                    .child(div().flex_1().min_h_0().child(self.navigator.clone())),
            )
            .child(center)
            .child(
                div()
                    .w(theme::PROPERTIES_WIDTH)
                    .flex_none()
                    .border_l_1()
                    .border_color(theme::border())
                    .child(self.properties.clone()),
            );

        div()
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::delete_selection))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::jump_to_code))
            .on_action(cx.listener(Self::toggle_preview))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::app_bg())
            .child(self.toolbar(cx))
            .child(main)
            .child(self.status_bar(cx))
            .when(self.easing_editor.read(cx).is_open(), |el| {
                el.child(self.easing_editor.clone())
            })
    }
}
