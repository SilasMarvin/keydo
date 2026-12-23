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
mod editorconfig;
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
#[doc(hidden)]
pub mod logging;
pub mod mark;
pub mod mode;
pub mod movement;
pub mod multiplexer;
pub mod notification;
pub mod object;
pub mod plugin;
pub mod position;
#[doc(hidden)]
pub mod provider;
pub mod runtime;
pub mod selection;
pub mod server;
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
}

pub type Tendril = smartstring::SmartString<smartstring::LazyCompact>;
