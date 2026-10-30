//! The protocol as it is spelled on the connection.

pub mod capabilities;
pub mod jsonrpc;
pub mod markup;
pub mod position;
pub mod progress;
pub mod registration;
pub mod sync;
pub mod transport;
pub mod uri;
pub mod workspace;

/// A buffer's mutation epoch as the document version the protocol carries.
pub const fn document_version(epoch: u64) -> i64 {
    // Saturating keeps versions monotonic where `as` would wrap them negative.
    if epoch > i64::MAX as u64 { i64::MAX } else { epoch as i64 }
}

#[cfg(test)]
mod tests {
    use super::document_version;

    #[test]
    fn an_epoch_past_what_the_protocol_can_carry_stops_rather_than_wrapping() {
        assert_eq!(document_version(0), 0);
        assert_eq!(document_version(7), 7);
        // `as i64` would make this negative and break the ordering staleness rests on.
        assert!(document_version(u64::MAX) > document_version(7));
    }
}
