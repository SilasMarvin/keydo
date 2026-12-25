use super::*;

#[test]
fn window_ids_read_show_and_serialize_as_their_number() {
    let id: WindowId = "42".parse().unwrap();
    assert_eq!(id, WindowId::new(42));
    assert_eq!(id.to_string(), "42");
    assert_eq!(serde_json::to_string(&id).unwrap(), "42");
    assert_eq!(serde_json::from_str::<WindowId>("42").unwrap(), id);
    assert!("42a".parse::<WindowId>().is_err());
}

#[test]
fn buffer_ids_read_show_and_serialize_as_their_number() {
    let id: BufferId = "42".parse().unwrap();
    assert_eq!(id, BufferId::new(42));
    assert_eq!(id.to_string(), "42");
    assert_eq!(serde_json::to_string(&id).unwrap(), "42");
    assert_eq!(serde_json::from_str::<BufferId>("42").unwrap(), id);
    assert!("42a".parse::<BufferId>().is_err());
}

#[test]
fn server_ids_read_and_show_as_their_number() {
    let id: ServerId = "18446744073709551615".parse().unwrap();
    assert_eq!(id, ServerId::new(u64::MAX));
    assert_eq!(id.to_string(), "18446744073709551615");
}

#[test]
fn text_that_is_not_a_number_is_not_an_id() {
    let err = "window".parse::<ServerId>().unwrap_err();
    assert_eq!(err.to_string(), "The id is not a 64-bit unsigned number");
    assert!(err.source().is_some());
    assert!("-1".parse::<ServerId>().is_err());
}

#[test]
fn ids_are_sent_as_their_number() {
    let number = rmp_serde::to_vec(&42u64).unwrap();
    assert_eq!(rmp_serde::to_vec(&WindowId::new(42)).unwrap(), number);
    assert_eq!(rmp_serde::to_vec(&BufferId::new(42)).unwrap(), number);
    assert_eq!(rmp_serde::to_vec(&ServerId::new(42)).unwrap(), number);
}
