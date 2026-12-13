//! Runs Qt Quick designs with no Qt: draws a `.qml` file with GPUI as Design Studio's
//! 2D view does, and runs its code in [`runtime`]. Design Studio's Play mode, the
//! desktop player and the browser player all use it.

pub mod bundle;
pub mod controls_paint;
pub mod gradient;
pub mod image_paint;
pub mod play;
pub mod render;
pub mod rotated_paint;
pub mod scripts;
pub mod shape_paint;
pub mod view;
