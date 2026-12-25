use super::document_version;

#[test]
fn an_epoch_past_what_the_protocol_can_carry_stops_rather_than_wrapping() {
    assert_eq!(document_version(0), 0);
    assert_eq!(document_version(7), 7);
    // `as i32` would make this negative and break the ordering staleness rests on.
    assert!(document_version(u64::MAX) > document_version(7));
}
