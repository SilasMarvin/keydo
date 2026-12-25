use super::*;

#[test]
fn a_name_interns_to_one_id() {
    let id = ScopeId::intern("scope.test.once");

    assert_eq!(ScopeId::intern("scope.test.once"), id);
    assert_eq!(id.name(), "scope.test.once");
    assert_eq!(ScopeId::of(id.highlight()), Some(id));
}

#[test]
fn a_scope_is_within_itself_and_the_scopes_it_extends() {
    let keyword = ScopeId::intern("keyword");

    assert!(keyword.is_within(keyword));
    assert!(ScopeId::intern("keyword.control").is_within(keyword));
    assert!(!ScopeId::intern("keywords").is_within(keyword));
    assert!(!keyword.is_within(ScopeId::intern("keyword.control")));
}

#[test]
fn a_highlight_no_scope_was_interned_as_names_none() {
    assert_eq!(ScopeId::of(Highlight::new(Highlight::MAX - 1)), None);
}
