//! Keydo's ids, and the data its engine and the `kdc` client exchange.
//!
//! A type belongs here when it is an id, or when the engine and `kdc` both need it, so that it
//! crosses the wire as itself rather than being rebuilt from parts on each side. Each is plain
//! data, with construction, access, parsing, display and serialization but no behavior of its own.
//! The protocol that carries them is in `keydo_server_common`, and what the engine does with them
//! is in `keydo_core`.

mod client_env;
mod cursor;
mod id;

pub use client_env::ClientEnv;
pub use cursor::CursorStyle;
pub use id::BufferId;
pub use id::ParseIdError;
pub use id::ServerId;
pub use id::WindowId;
