//! A language server protocol client: transport, framing, and request correlation.
//!
//! Deliberately free of any keydo dependency. It speaks `lsp_types` and leaves every
//! coordinate conversion to the caller, so the protocol half can be exercised against a fake
//! server with no editor involved.

pub mod jsonrpc;
pub mod transport;

pub use lsp_types;
