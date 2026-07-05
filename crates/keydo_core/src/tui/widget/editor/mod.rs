pub mod builtin_movements;
#[allow(clippy::module_inception)]
pub mod editor;
pub mod movement;

pub use editor::Editor;
pub use editor::NoopEditorMovementFactory;
