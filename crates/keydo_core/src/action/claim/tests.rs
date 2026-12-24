use super::*;

#[test]
fn keys_are_written_as_in_a_binding_and_keep_their_order() {
    let keys = KeyList::new([("w", "Word"), ("(", "Parentheses"), ("Enter", "Line Breaks")]);
    let listed: Vec<String> = keys.iter().map(|(key, title)| format!("{key}:{title}")).collect();
    assert_eq!(listed, ["w:Word", "(:Parentheses", "Enter:Line Breaks"]);
}

#[test]
#[should_panic(expected = "Invalid key \"w W\"")]
fn a_sequence_is_not_a_key() {
    KeyList::new([("w W", "Word")]);
}
