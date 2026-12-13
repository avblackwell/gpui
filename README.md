# Design Studio (GPUI)

A Qt Design Studio-style editor built on [GPUI](https://crates.io/crates/gpui) 0.3.

The window shows a sample scene from the shared document model:

- **Navigator** (left): the item tree. Click to select (shift or ctrl/cmd to add), ↑ ↓ to reorder.
- **2D canvas** (center): the design surface. Click to select, drag to move, Escape cancels a drag.
- **Timeline** (bottom of center): placeholder keyframe tracks and playhead.
- **Properties** (right): properties of the selected item, generated from its type. Type a value
  and press Enter, drag a number's label to scrub it, ↺ resets a value.
- **Toolbar**: new, open and save, undo and redo, add and delete items, and pick the state being edited (base or a
  named state such as `pressed`).

Every edit is undoable (ctrl/cmd-Z, ctrl/cmd-shift-Z). While a property field has focus, undo
first undoes your typing in that field.

## Files

Scenes are saved as `.scene.ron` files: RON text with one block per item, keyed by stable
ids, holding only the properties that are set. They diff and merge cleanly in git.

- **New** (ctrl/cmd-N), **Open** (ctrl/cmd-O), **Save** (ctrl/cmd-S), **Save As**
  (ctrl/cmd-shift-S). `cargo run -p studio -- path/to/file.scene.ron` opens a file at start.
- The window title and status bar show the file name, with `*` / "(modified)" when there are
  unsaved changes. Undoing back to the saved content makes it clean again; selecting items or
  switching the edited state never does.
- New, Open and closing the window ask to save unsaved changes first.
- Saving keeps the undo history; opening a file starts a fresh one. Files are written to a
  temporary file and renamed into place, so a failed save never leaves a half-written scene.
- Opening validates the whole file (known types and properties, value kinds, unique names, a
  single tree) and leaves the current scene alone if anything is wrong.

## Running

```sh
cargo run -p studio
```

Requires a recent stable Rust toolchain (tested with 1.100; gpui 0.3 does not build on 1.97).

On Linux you also need a Vulkan driver and the xkbcommon / Wayland dev packages, e.g. on Debian/Ubuntu:

```sh
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev mesa-vulkan-drivers
```

## Layout

```
crates/scene/src/          the document model, no GPUI dependency
  document.rs      SceneDocument, Item, State, resolve()
  op.rs            Op (each returns its inverse), transactions, change sets
  history.rs       undo/redo stacks with coalescing, gestures, and the saved position
  types.rs         TypeRegistry: built-in types, their properties and defaults
  value.rs         PropValue, PropKind, parsing and display
  file.rs          the .scene.ron format: save, load and validation
  sample.rs        the sample "Screen01" scene

crates/studio/src/
  main.rs          opens the window
  workspace.rs     root view: toolbar, docked panels, status bar; handles undo and redo
  document.rs      the Document entity: wraps the scene, emits DocEvent::Changed
  selection.rs     the shared Selection entity
  commands.rs      add, delete and reorder items
  files.rs         new, open, save and save as, and the "save changes?" prompt
  actions.rs       editor actions and key bindings
  text_field.rs    single-line text field with its own typing undo
  theme.rs         shared colors and sizes
  panels/          navigator, canvas, properties, timeline
```

## Tests

```sh
cargo test --workspace
```

`crates/scene/tests/undo.rs` applies random op sequences, undoes them all and checks the
document matches the start, then redoes them all and checks it matches the end.
