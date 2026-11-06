pub mod builtin_movements;
#[allow(clippy::module_inception)]
pub mod editor;
pub mod events;
pub mod movement;
#[cfg(test)]
mod screen_tests;

pub use editor::Editor;
pub use editor::NoopEditorMovementFactory;
