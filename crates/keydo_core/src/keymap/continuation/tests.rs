use super::*;
use crate::keymap::KeySequence;

#[test]
fn letters_come_first_and_modifiers_last() {
    let keys = KeySequence::from("Ctrl+a Down / b A a Space");
    let mut chords = keys.chords_only().expect("no Leader");
    chords.sort_by_key(sort_key);
    let order: Vec<String> = chords.iter().map(ToString::to_string).collect();
    assert_eq!(order, ["a", "A", "b", "/", "Down", "Space", "Ctrl+a"]);
}
