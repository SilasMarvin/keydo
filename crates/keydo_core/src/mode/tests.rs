use super::*;

#[test]
fn each_shared_mode_id_is_reported_once() {
    let [a, b, c] = [ModeId::new("a"), ModeId::new("b"), ModeId::new("c")];

    assert_eq!(duplicates([b, a, b, c, a, b]), [a, b]);
}
