# Design Studio (GPUI)

A Qt Design Studio-style editor built on [GPUI](https://crates.io/crates/gpui) 0.3.

The window currently shows the editor layout with placeholder content:

- **Navigator** (left): the item tree of the open `.ui.qml` document
- **2D canvas** (center): the design surface
- **Timeline** (bottom of center): keyframe tracks and playhead
- **Properties** (right): properties of the selected item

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
crates/studio/src/
  main.rs          opens the window
  workspace.rs     root view: toolbar, docked panels, status bar
  theme.rs         shared colors and sizes
  panels/          navigator, canvas, properties, timeline
```
