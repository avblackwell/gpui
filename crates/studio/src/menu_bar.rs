//! The menu bar: File, Edit, View and Help, each a list of editor commands with their
//! shortcuts. Ctrl+Alt+M hides and shows it. Every entry dispatches an action, so the
//! menus do exactly what the shortcuts do. On macOS the same menus also go to the
//! system menu bar.

use gpui::{
    anchored, deferred, div, point, prelude::*, px, Action, App, Context, IntoElement, Pixels,
    Point, Render, SharedString, Window,
};

use crate::actions::*;
use crate::panels::canvas::{ZoomActual, ZoomFitAll, ZoomFitSelection, ZoomIn, ZoomOut};
use crate::theme;

/// One entry of a menu.
pub enum Entry {
    Command {
        label: &'static str,
        /// Keys as typed on Linux and Windows, such as `ctrl-shift-n`.
        keys: Option<&'static str>,
        action: Box<dyn Action>,
    },
    Separator,
}

pub struct MenuSpec {
    pub name: &'static str,
    pub entries: Vec<Entry>,
}

fn cmd(label: &'static str, keys: Option<&'static str>, action: impl Action) -> Entry {
    Entry::Command {
        label,
        keys,
        action: Box::new(action),
    }
}

/// The menus, in order.
pub fn menus() -> Vec<MenuSpec> {
    use Entry::Separator;
    vec![
        MenuSpec {
            name: "File",
            entries: vec![
                cmd("New File", Some("ctrl-n"), NewFile),
                cmd(
                    "New File from Template...",
                    Some("ctrl-alt-n"),
                    NewFileFromTemplate,
                ),
                cmd("New Project...", Some("ctrl-shift-n"), NewProject),
                Separator,
                cmd("Open...", Some("ctrl-o"), OpenFile),
                cmd("Import Design (Qt Bridge)...", None, ImportDesign),
                cmd(
                    "Generate Build Files (CMake, Python)",
                    None,
                    GenerateBuildFiles,
                ),
                cmd("Export for Design Player...", None, ExportForPlayer),
                Separator,
                cmd("Save", Some("ctrl-s"), Save),
                cmd("Save As...", Some("ctrl-shift-s"), SaveAs),
                Separator,
                cmd("Close File", Some("ctrl-w"), CloseFile),
                Separator,
                cmd("Back", Some("alt-left"), GoBack),
                cmd("Forward", Some("alt-right"), GoForward),
                cmd("Next Open File", Some("ctrl-tab"), NextFile),
            ],
        },
        MenuSpec {
            name: "Edit",
            entries: vec![
                cmd("Undo", Some("ctrl-z"), Undo),
                cmd("Redo", Some("ctrl-shift-z"), Redo),
                Separator,
                cmd("Cut", Some("ctrl-x"), CutItems),
                cmd("Copy", Some("ctrl-c"), CopyItems),
                cmd("Paste", Some("ctrl-v"), PasteItems),
                cmd("Duplicate", Some("ctrl-d"), DuplicateItems),
                cmd("Delete", Some("delete"), DeleteSelection),
                cmd("Select All", Some("ctrl-a"), SelectAllItems),
                Separator,
                cmd("Edit Annotation...", None, EditAnnotation),
                cmd("Edit File Annotation...", None, EditFileAnnotation),
                cmd("Edit List Model...", None, EditListModel),
                Separator,
                cmd("Create Component", None, CreateComponent),
                cmd("Go into Component", Some("f2"), GoIntoComponent),
                cmd("Go Back from Component", None, GoBackFromComponent),
                Separator,
                cmd("Jump to Code", Some("f4"), JumpToCode),
                Separator,
                cmd("Preferences...", Some("ctrl-,"), OpenPreferences),
            ],
        },
        MenuSpec {
            name: "View",
            entries: vec![
                cmd("Welcome", Some("ctrl-1"), ShowWelcome),
                cmd("Design", Some("ctrl-2"), ShowDesign),
                Separator,
                cmd("Zoom In", Some("ctrl-="), ZoomIn),
                cmd("Zoom Out", Some("ctrl--"), ZoomOut),
                cmd("Actual Size", None, ZoomActual),
                cmd("Fit All", Some("ctrl-0"), ZoomFitAll),
                cmd("Fit Selection", None, ZoomFitSelection),
                Separator,
                cmd("Isolate Selection", Some("shift-b"), IsolateSelection),
                cmd("Show All", Some("alt-b"), ShowAll),
                Separator,
                cmd("Live Preview", Some("alt-p"), TogglePreview),
                cmd("Run Simulated Data", None, ToggleSimulatedData),
                cmd("Run Project", Some("ctrl-r"), RunProject),
                Separator,
                cmd("Hide Menu Bar", Some("ctrl-alt-m"), ToggleMenuBar),
            ],
        },
        MenuSpec {
            name: "Debug",
            entries: vec![
                cmd("Start Debugging / Continue", Some("f5"), StartDebugging),
                cmd("Pause", None, PauseDebugging),
                cmd("Stop Debugging", Some("shift-f5"), StopDebugging),
                Separator,
                cmd("Step Over", Some("f10"), StepOver),
                cmd("Step Into", Some("f11"), StepInto),
                cmd("Step Out", Some("shift-f11"), StepOut),
                Separator,
                cmd("Record Performance", None, ToggleRecording),
            ],
        },
        MenuSpec {
            name: "Help",
            entries: vec![
                cmd("Context Help", Some("f1"), ContextHelp),
                cmd("Qt Design Studio Manual", None, OpenManual),
                cmd("UI Tour", None, StartUiTour),
                cmd("Keyboard Shortcuts", None, OpenShortcuts),
                Separator,
                cmd("About Design Studio", None, ShowAbout),
            ],
        },
    ]
}

/// Keys as the platform writes them: `Ctrl+Shift+N`, or `⌘⇧N` on macOS.
pub fn shortcut_text(keys: &str) -> String {
    let mac = cfg!(target_os = "macos");
    let parts: Vec<&str> = match keys.strip_suffix("--") {
        Some(rest) => {
            let mut p: Vec<&str> = rest.split('-').collect();
            p.push("-");
            p
        }
        None => keys.split('-').collect(),
    };
    let (key, modifiers) = parts.split_last().expect("keys are not empty");
    let mut out: Vec<String> = modifiers
        .iter()
        .map(|m| {
            match (*m, mac) {
                ("ctrl", true) => "⌘",
                ("ctrl", false) => "Ctrl",
                ("shift", true) => "⇧",
                ("shift", false) => "Shift",
                ("alt", true) => "⌥",
                ("alt", false) => "Alt",
                (other, _) => other,
            }
            .to_string()
        })
        .collect();
    let key = match *key {
        "delete" => "Del".to_string(),
        k => k.to_uppercase(),
    };
    out.push(key);
    out.join(if mac { "" } else { "+" })
}

/// The menus for the system menu bar, where there is one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn system_menus() -> Vec<gpui::Menu> {
    menus()
        .into_iter()
        .map(|menu| gpui::Menu {
            name: menu.name.into(),
            items: menu
                .entries
                .into_iter()
                .map(|entry| match entry {
                    Entry::Separator => gpui::MenuItem::separator(),
                    Entry::Command { label, action, .. } => gpui::MenuItem::Action {
                        name: label.into(),
                        action,
                        os_action: None,
                        checked: false,
                        disabled: false,
                    },
                })
                .collect(),
            disabled: false,
        })
        .collect()
}

pub struct MenuBar {
    /// The open menu and where its list starts.
    open: Option<(usize, Point<Pixels>)>,
}

impl MenuBar {
    pub fn new() -> Self {
        Self { open: None }
    }
}

impl Render for MenuBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menus = menus();
        let open = self.open;
        let mut bar = div()
            .id("menu-bar")
            .flex()
            .items_center()
            .h(px(24.))
            .px_1()
            .bg(theme::header_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::text());
        for (ix, menu) in menus.iter().enumerate() {
            let is_open = open.is_some_and(|(o, _)| o == ix);
            bar = bar.child(
                div()
                    .id(("menu", ix))
                    .px_2()
                    .h_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(is_open, |el| el.bg(theme::selection()))
                    .hover(|s| s.bg(theme::selection()))
                    .child(menu.name)
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        this.open = if this.open.is_some_and(|(o, _)| o == ix) {
                            None
                        } else {
                            let at = event.position();
                            Some((ix, point(at.x - px(12.), px(24.))))
                        };
                        cx.notify();
                    }))
                    // While one menu is open, pointing at another opens it.
                    .on_mouse_move(cx.listener(
                        move |this, event: &gpui::MouseMoveEvent, _, cx| {
                            if this.open.is_some_and(|(o, _)| o != ix) {
                                this.open = Some((ix, point(event.position.x - px(12.), px(24.))));
                                cx.notify();
                            }
                        },
                    )),
            );
        }
        let list = open.and_then(|(ix, at)| {
            let menu = menus.into_iter().nth(ix)?;
            let mut list = div()
                .id("menu-list")
                .occlude()
                .min_w(px(220.))
                .py_1()
                .bg(theme::panel_bg())
                .border_1()
                .border_color(theme::border())
                .rounded_sm()
                .shadow_lg()
                .text_xs()
                .text_color(theme::text())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.open = None;
                    cx.notify();
                }));
            for (row, entry) in menu.entries.into_iter().enumerate() {
                list = match entry {
                    Entry::Separator => list.child(div().my_1().h(px(1.)).bg(theme::border())),
                    Entry::Command {
                        label,
                        keys,
                        action,
                    } => list.child(
                        div()
                            .id(SharedString::from(format!("menu-{ix}-{row}")))
                            .flex()
                            .justify_between()
                            .gap_4()
                            .px_3()
                            .py_0p5()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::selection()))
                            .child(label)
                            .children(keys.map(|k| {
                                div()
                                    .text_color(theme::text_muted())
                                    .child(shortcut_text(k))
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open = None;
                                cx.notify();
                                window.dispatch_action(action.boxed_clone(), cx);
                            })),
                    ),
                };
            }
            Some(deferred(anchored().position(at).snap_to_window().child(list)).with_priority(3))
        });
        bar.children(list)
    }
}

/// Opens Qt Design Studio's manual in the browser.
pub fn open_manual(cx: &mut App) {
    cx.open_url(crate::help::MANUAL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_list_commands_and_shortcuts() {
        let menus = menus();
        let names: Vec<_> = menus.iter().map(|m| m.name).collect();
        assert_eq!(names, ["File", "Edit", "View", "Debug", "Help"]);
        let labels: Vec<&str> = menus
            .iter()
            .flat_map(|m| &m.entries)
            .filter_map(|e| match e {
                Entry::Command { label, .. } => Some(*label),
                Entry::Separator => None,
            })
            .collect();
        for label in ["New File", "Save As...", "Undo", "Fit All", "Hide Menu Bar"] {
            assert!(labels.contains(&label), "{label}");
        }
        if !cfg!(target_os = "macos") {
            assert_eq!(shortcut_text("ctrl-shift-n"), "Ctrl+Shift+N");
            assert_eq!(shortcut_text("ctrl--"), "Ctrl+-");
            assert_eq!(shortcut_text("f4"), "F4");
            assert_eq!(shortcut_text("delete"), "Del");
        }
        assert_eq!(system_menus().len(), 5);
    }
}
