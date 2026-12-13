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
        KeyBinding::new("escape", Cancel, Some("Workspace")),
        KeyBinding::new("delete", DeleteSelection, Some("Workspace")),
        KeyBinding::new("backspace", DeleteSelection, Some("Workspace")),
    ]);
    crate::text_field::bind_keys(cx);
}
