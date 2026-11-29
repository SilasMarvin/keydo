mod commands;
mod cursor;
mod detach;
mod handle;
pub(crate) mod listener;
mod pending_keys;
#[allow(clippy::module_inception)]
mod window;

/// How many settle passes run in a row before a settle that never stops writing is given up on.
pub const SETTLE_PASSES: usize = 4;

pub use commands::ReachFn;
pub use commands::WindowOp;
pub use cursor::CursorRenderInfo;
pub use cursor::PrimaryCursor;
pub use handle::ActiveHandle;
pub use handle::ActiveWidget;
pub use handle::Handle;
pub use listener::EventHandler;
pub use listener::EventHandlerWithContext;
pub use listener::EventHandlerWithoutContext;
pub use pending_keys::KeyOutcome;
pub use pending_keys::PendingKeysSnapshot;
pub use window::FocusId;
pub use window::OriginContext;
pub use window::Window;
pub use window::WindowClosed;
pub use window::WindowCommandError;
pub use window::WindowError;
pub use window::WindowEventDispatchError;
pub use window::WindowId;
pub use window::WindowLayout;
pub use window::WindowOpened;
