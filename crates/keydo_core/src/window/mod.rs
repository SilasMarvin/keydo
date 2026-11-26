mod commands;
mod cursor;
mod detach;
mod handle;
mod listener;
mod ops;
mod pending_keys;
#[allow(clippy::module_inception)]
mod window;

/// How many settle passes run in a row before a settle that never stops writing is given up on.
pub const SETTLE_PASSES: usize = 4;

pub use commands::ReachFn;
pub use commands::WindowOp;
pub use cursor::CursorRenderInfo;
pub use cursor::PrimaryCursor;
pub(crate) use detach::TakenWidget;
pub use handle::AttachedFloat;
pub use handle::FocusHandle;
pub use handle::RenderHandle;
pub use ops::WindowContext;
pub use ops::WindowEventBinder;
pub use ops::WindowEventBinderWithTarget;
pub use ops::WindowView;
pub use pending_keys::KeyOutcome;
pub use pending_keys::PendingKeysSnapshot;
pub use window::ActiveHandle;
pub use window::ActiveWidget;
pub use window::FocusId;
pub use window::OriginContext;
pub use window::Window;
pub use window::WindowClosed;
pub use window::WindowCommandError;
pub use window::WindowError;
pub use window::WindowEventDispatchError;
pub use window::WindowId;
pub use window::WindowOpened;
