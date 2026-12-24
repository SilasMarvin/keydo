use super::*;
use crate::term::KeyCode;
use crate::term::KeyModifiers;

fn choices() -> KeyChoices<String> {
    KeyChoices::new()
        .key('w', "Word", "word".to_owned())
        .key(KeyCode::Enter, "Line", "line".to_owned())
        .or_char("Other", |ch| (ch != 'z').then(|| format!("other {ch}")))
}

#[test]
fn a_key_stands_for_its_value_and_any_other_character_for_what_is_read() {
    let read = |key: KeyChord| choices().value(&key);
    assert_eq!(read('w'.into()).as_deref(), Some("word"));
    assert_eq!(read(KeyCode::Enter.into()).as_deref(), Some("line"));
    assert_eq!(read('*'.into()).as_deref(), Some("other *"));
    assert_eq!(read('z'.into()), None, "refused");
    assert_eq!(read(KeyCode::Esc.into()), None, "not a character");
    let held = KeyChord { code: KeyCode::Char('w'), modifiers: KeyModifiers::CONTROL };
    assert_eq!(read(held), None, "nor is one held with a modifier");
}

#[test]
fn a_key_added_again_replaces_the_first() {
    let choices = choices().key('w', "Long Word", "long".to_owned());
    let titles: Vec<Tendril> = choices.listed().into_iter().map(|(_, title)| title).collect();
    assert_eq!(titles, ["Line", "Long Word"].map(Tendril::from));
    assert_eq!(choices.value(&'w'.into()).as_deref(), Some("long"));
}
