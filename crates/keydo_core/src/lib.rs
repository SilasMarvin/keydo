//! The plugin API, the editor model and the engine that runs them, with no transport.
//!
//! A plugin implements [`plugin::Plugin`] and registers its actions, events, modes and widgets
//! through [`plugin::registrar::PluginRegistrar`]; its handlers read and change the editor through
//! the contexts in [`context`]. An editor adds plugins to an [`editor::EditorBuilder`], builds an
//! [`editor::Editor`] and runs it in an [`engine::Engine`], reaching it through an
//! [`engine::EngineHandle`] and drawing each window through an [`engine::WindowClient`]. The
//! `test-support` feature adds `test::engine`, for driving an engine in a plugin's tests.
pub mod action;
pub mod attachment;
pub mod buffer;
pub mod catalog;
pub mod chars;
pub mod command;
pub mod comment;
pub mod config;
pub mod context;
pub mod diff;
pub mod dispatch;
pub mod editor;
mod editorconfig;
pub mod engine;
pub mod event;
pub mod extensions;
pub mod format;
pub mod graphemes;
pub mod history;
pub mod indent;
pub mod input;
pub mod keymap;
pub mod line_ending;
pub mod live_config;
pub mod logging;
pub mod mark;
pub mod mode;
pub mod movement;
pub mod multiplexer;
pub mod notification;
pub mod object;
pub mod plugin;
pub mod position;
pub mod provider;
pub mod runtime;
pub mod selection;
pub mod settings;
pub mod syntax;
pub mod term;
pub mod test;
pub mod theme;
pub mod transaction;
pub mod tui;
pub mod watch;
pub mod whitespace;
pub mod window;
mod workspace;

/// What the macros expand to. Not part of the API: it changes without notice.
#[doc(hidden)]
pub mod __private {
    pub use inventory;

    pub use crate::action::registration::Registration;
    pub use crate::action::registration::WidgetOf;
    pub use crate::action::registration::register;
    pub use crate::action::registration::register_any_mode;
    pub use crate::action::registration::register_in;
    pub use crate::keymap::scope::ScopeOf;
    pub use crate::mode::registration::ModeRegistration;
    pub use crate::mode::registration::scope_of;
}

pub type Tendril = smartstring::SmartString<smartstring::LazyCompact>;
