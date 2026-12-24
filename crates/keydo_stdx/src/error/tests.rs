use std::fmt;

use super::*;

#[derive(Debug)]
struct Layer(&'static str, Option<Box<Layer>>);

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Error for Layer {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.1.as_deref().map(|it| it as _)
    }
}

fn chain(texts: &[&'static str]) -> Layer {
    texts.iter().rev().fold(None, |under, text| Some(Layer(text, under.map(Box::new)))).unwrap()
}

#[test]
fn each_cause_follows_the_error_once() {
    let err = chain(&["Could not open", "Could not read", "gone"]);

    assert_eq!(with_causes(&err), "Could not open: Could not read: gone");
}

#[test]
fn a_cause_its_parent_already_ends_with_is_left_out() {
    let err = chain(&["Could not parse: bad flag", "bad flag"]);

    assert_eq!(with_causes(&err), "Could not parse: bad flag");
}

#[test]
fn a_cause_at_the_end_of_a_word_is_kept() {
    let err = chain(&["Could not save a", "a"]);

    assert_eq!(with_causes(&err), "Could not save a: a");
}

#[test]
fn a_transparent_parent_shows_its_cause_once() {
    let err = chain(&["Could not open", "Could not read", "Could not read", "gone"]);

    assert_eq!(with_causes(&err), "Could not open: Could not read: gone");
}

#[test]
fn an_empty_text_is_left_out() {
    assert_eq!(with_causes(&chain(&["", "Could not read", "gone"])), "Could not read: gone");
    assert_eq!(with_causes(&chain(&["Could not open", "", "gone"])), "Could not open: gone");
}

#[test]
fn a_short_cause_inside_its_parents_words_is_kept() {
    let err = chain(&["Could not save a.rs", "a"]);

    assert_eq!(with_causes(&err), "Could not save a.rs: a");
}

#[test]
fn a_cause_is_compared_with_its_parent_alone() {
    let err = chain(&["Could not save: denied", "Could not write", "denied"]);

    assert_eq!(with_causes(&err), "Could not save: denied: Could not write: denied");
}

#[test]
fn a_cause_under_an_empty_one_is_compared_with_the_last_that_said_something() {
    let err = chain(&["X: gone", "", "gone"]);

    assert_eq!(with_causes(&err), "X: gone");
}
