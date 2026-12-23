mod auto_indent;
pub mod builtin_movements;
#[allow(clippy::module_inception)]
mod editor;
pub mod events;
mod indenting;
pub mod movement;
#[cfg(test)]
mod screen_tests;
mod textobjects;

pub use editor::Editor;
pub use editor::NoopEditorMovementFactory;
