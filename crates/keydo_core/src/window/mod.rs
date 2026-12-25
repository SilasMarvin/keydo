mod claim;
mod commands;
mod cursor;
mod detach;
pub mod handle;
pub mod listener;
mod pending_keys;
#[allow(clippy::module_inception)]
mod window;

/// How many settle passes run in a row before a settle that never stops writing is given up on.
pub(crate) const SETTLE_PASSES: usize = 4;

pub(crate) use claim::ActiveClaim;
pub(crate) use commands::ReachFn;
pub(crate) use commands::WindowOp;
pub use cursor::CursorRenderInfo;
pub use cursor::PrimaryCursor;
pub(crate) use pending_keys::KeyOutcome;
pub use pending_keys::PendingKeysSnapshot;
pub use window::FocusId;
pub use window::ModeChange;
pub use window::ModeChanged;
pub use window::OriginContext;
pub use window::Window;
pub use window::WindowClosed;
pub use window::WindowCommandError;
pub use window::WindowError;
pub use window::WindowEventDispatchError;
pub use window::WindowId;
pub use window::WindowLayout;
pub use window::WindowOpened;
