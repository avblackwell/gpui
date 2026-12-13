//! Editor-wide actions and their key bindings.

use gpui::{actions, App, KeyBinding};

actions!(
    studio,
    [
        /// Undo the last document edit. A focused text field handles it first, for its
        /// own typing undo.
        Undo,
        /// Redo the last undone document edit.
        Redo,
        /// Cancel the gesture in progress, such as a drag.
        Cancel,
        /// Delete the selected items.
        DeleteSelection,
        /// Start a new, untitled scene.
        NewFile,
        /// Open a scene file.
        OpenFile,
        /// Create a project from a preset.
        NewProject,
        /// Create a file from a template in the project.
        NewFileFromTemplate,
        /// Show the Welcome page.
        ShowWelcome,
        /// Leave the Welcome page for the editor.
        ShowDesign,
        /// Close the file being edited, offering to save it first.
        CloseFile,
        /// Save the scene, asking for a file name the first time.
        Save,
        /// Save the scene to a new file.
        SaveAs,
        /// Show the selected item's code in the Code view.
        JumpToCode,
        /// Start or stop running the scene in Qt's QML runtime.
        TogglePreview,
        /// Run or pause the timers in the simulated data the 2D view shows.
        ToggleSimulatedData,
        /// Show only the selected items on the canvas.
        IsolateSelection,
        /// Show every item again after Isolate Selection.
        ShowAll,
        /// Edit the selected item's annotation.
        EditAnnotation,
        /// Edit the file's annotation and review status.
        EditFileAnnotation,
        /// Edit the selected list model, or the model of the selected view, as a grid.
        EditListModel,
        /// Hide or show the menu bar.
        ToggleMenuBar,
        /// Open Qt Design Studio's manual in the browser.
        OpenManual,
        /// Walk through the parts of the window, one at a time.
        StartUiTour,
        /// List the keyboard shortcuts.
        OpenShortcuts,
        /// Show what this editor is.
        ShowAbout,
        /// Open the Preferences dialog.
        OpenPreferences,
        /// Open the documentation for the property, type or item in focus.
        ContextHelp,
        /// Move the selected item into a component file of its own.
        CreateComponent,
        /// Open the selected instance's component file.
        GoIntoComponent,
        /// Return from a component to the file it was entered from.
        GoBackFromComponent,
        /// Import a Qt Bridge export from a design tool.
        ImportDesign,
        /// Start or stop recording frame times from the live preview.
        ToggleRecording,
        /// Run the open file with the QML debugger, or continue when paused.
        StartDebugging,
        /// Run on from a breakpoint.
        ContinueDebugging,
        /// Stop the program being debugged wherever it is.
        PauseDebugging,
        /// End the debugging run.
        StopDebugging,
        /// Run the current line, stepping over calls.
        StepOver,
        /// Step into the call on the current line.
        StepInto,
        /// Run to the end of the current function.
        StepOut,
        /// Write CMake build files and C++ and Python entry points for the project.
        GenerateBuildFiles,
        /// Start or stop the whole project in the Design Player, from its saved files.
        RunProject,
        /// Pack the project into one file the Design Player runs.
        ExportForPlayer,
        /// Show the file shown before this one.
        GoBack,
        /// Show the file walked back from.
        GoForward,
        /// Show the next open file.
        NextFile,
        /// Copy the selected items to the clipboard as QML.
        CopyItems,
        /// Copy the selected items, then delete them.
        CutItems,
        /// Paste items from QML on the clipboard after the selection.
        PasteItems,
        /// Copy the selected items in place.
        DuplicateItems,
        /// Select the selected item's siblings, or every top-level item.
        SelectAllItems,
        /// Move the selection one unit left.
        NudgeLeft,
        /// Move the selection one unit right.
        NudgeRight,
        /// Move the selection one unit up.
        NudgeUp,
        /// Move the selection one unit down.
        NudgeDown,
        /// Move the selection ten units left.
        NudgeLeftFar,
        /// Move the selection ten units right.
        NudgeRightFar,
        /// Move the selection ten units up.
        NudgeUpFar,
        /// Move the selection ten units down.
        NudgeDownFar,
    ]
);

/// Prefixes a keystroke with the platform's primary modifier: cmd on macOS, ctrl elsewhere.
macro_rules! secondary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}
pub(crate) use secondary;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(secondary!("z"), Undo, None),
        KeyBinding::new(secondary!("shift-z"), Redo, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-y", Redo, None),
        KeyBinding::new(secondary!("n"), NewFile, None),
        KeyBinding::new(secondary!("o"), OpenFile, None),
        KeyBinding::new(secondary!("s"), Save, None),
        KeyBinding::new(secondary!("w"), CloseFile, None),
        KeyBinding::new(secondary!("shift-n"), NewProject, None),
        KeyBinding::new(secondary!("alt-n"), NewFileFromTemplate, None),
        KeyBinding::new(secondary!("1"), ShowWelcome, None),
        KeyBinding::new(secondary!("2"), ShowDesign, None),
        KeyBinding::new(secondary!("shift-s"), SaveAs, None),
        KeyBinding::new("f4", JumpToCode, None),
        KeyBinding::new(secondary!("alt-m"), ToggleMenuBar, None),
        KeyBinding::new(secondary!(","), OpenPreferences, None),
        KeyBinding::new("f1", ContextHelp, None),
        KeyBinding::new("f5", StartDebugging, None),
        KeyBinding::new("shift-f5", StopDebugging, None),
        KeyBinding::new("f10", StepOver, None),
        KeyBinding::new("f11", StepInto, None),
        KeyBinding::new("shift-f11", StepOut, None),
        KeyBinding::new("f2", GoIntoComponent, Some("Navigator")),
        KeyBinding::new("f2", GoIntoComponent, Some("Canvas")),
        KeyBinding::new("alt-p", TogglePreview, None),
        KeyBinding::new(secondary!("r"), RunProject, None),
        KeyBinding::new("alt-left", GoBack, Some("Workspace")),
        KeyBinding::new("alt-right", GoForward, Some("Workspace")),
        KeyBinding::new("ctrl-tab", NextFile, None),
        KeyBinding::new("shift-b", IsolateSelection, Some("Navigator")),
        KeyBinding::new("shift-b", IsolateSelection, Some("Canvas")),
        KeyBinding::new("alt-b", ShowAll, Some("Navigator")),
        KeyBinding::new("alt-b", ShowAll, Some("Canvas")),
        KeyBinding::new("escape", Cancel, Some("Workspace")),
        // Text fields and the code editor bind the same keys in their own, deeper contexts.
        KeyBinding::new(secondary!("c"), CopyItems, Some("Workspace")),
        KeyBinding::new(secondary!("x"), CutItems, Some("Workspace")),
        KeyBinding::new(secondary!("v"), PasteItems, Some("Workspace")),
        KeyBinding::new(secondary!("d"), DuplicateItems, Some("Workspace")),
        KeyBinding::new(secondary!("a"), SelectAllItems, Some("Workspace")),
        KeyBinding::new("left", NudgeLeft, Some("Canvas")),
        KeyBinding::new("right", NudgeRight, Some("Canvas")),
        KeyBinding::new("up", NudgeUp, Some("Canvas")),
        KeyBinding::new("down", NudgeDown, Some("Canvas")),
        KeyBinding::new("shift-left", NudgeLeftFar, Some("Canvas")),
        KeyBinding::new("shift-right", NudgeRightFar, Some("Canvas")),
        KeyBinding::new("shift-up", NudgeUpFar, Some("Canvas")),
        KeyBinding::new("shift-down", NudgeDownFar, Some("Canvas")),
        KeyBinding::new("delete", DeleteSelection, Some("Workspace")),
        KeyBinding::new("backspace", DeleteSelection, Some("Workspace")),
    ]);
    crate::text_field::bind_keys(cx);
    crate::code::editor::bind_keys(cx);
    crate::code::view::bind_keys(cx);
    crate::panels::timeline::bind_keys(cx);
    crate::panels::curves::bind_keys(cx);
    crate::panels::canvas::bind_keys(cx);
}
