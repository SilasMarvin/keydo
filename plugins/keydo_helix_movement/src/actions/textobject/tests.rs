use super::*;

#[test]
fn every_letter_that_names_an_object_is_listed() {
    for letter in ('a'..='z').chain('A'..='Z') {
        let listed = OBJECTS.iter().any(|(key, _)| *key == letter.to_string());
        assert_eq!(object_named(letter).is_some(), listed, "{letter}");
    }
}
