use super::*;

fn scopes(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn a_capture_is_drawn_in_the_scope_matching_most_of_it() {
    let scopes = scopes(&["keyword", "keyword.control", "string"]);

    assert_eq!(best_scope("keyword.control.import", &scopes), Some(Highlight::new(1)));
    assert_eq!(best_scope("keyword.operator", &scopes), Some(Highlight::new(0)));
    assert_eq!(best_scope("comment", &scopes), None);
}

#[test]
fn a_scope_longer_than_the_capture_does_not_match_it() {
    let scopes = scopes(&["keyword.control.import"]);

    assert_eq!(best_scope("keyword.control", &scopes), None);
}

#[test]
fn new_scopes_are_a_new_generation() {
    let loader = Loader::default();
    let before = loader.scopes.load().generation;

    loader.set_scopes(scopes(&["keyword"]));

    let after = loader.scopes.load();
    assert_eq!(after.generation, before + 1);
    assert_eq!(after.names, ["keyword"]);
}
