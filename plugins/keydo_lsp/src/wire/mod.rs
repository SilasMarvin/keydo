//! The protocol as it is spelled on the connection.

pub mod capabilities;
pub mod decode;
pub mod jsonrpc;
pub mod markup;
pub mod position;
pub mod progress;
pub mod sync;
pub mod transport;
pub mod uri;
pub mod workspace;

/// A buffer's mutation epoch as the document version the protocol carries.
pub const fn document_version(epoch: u64) -> i32 {
    // Saturating keeps versions monotonic where `as` would wrap them negative.
    if epoch > i32::MAX as u64 { i32::MAX } else { epoch as i32 }
}

#[cfg(test)]
mod tests;
