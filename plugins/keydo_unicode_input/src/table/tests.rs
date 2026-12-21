use super::*;

fn table(entries: &[(&str, &str)]) -> Table {
    let mut table = Table::default();
    table.extend(entries.iter().map(|&(key, symbol)| (key.to_string(), symbol.to_string())));
    table
}

#[test]
fn the_vendored_table_parses_whole_and_in_order() {
    let lean = Table::lean();

    assert_eq!(lean.entries.len(), 1865);
    assert_eq!(lean.entries[0], ("{}".to_string(), "{$CURSOR}".to_string()));
    assert_eq!(lean.symbol("alpha"), Some("α"));
}

#[test]
fn the_shortest_key_a_text_begins_wins() {
    let lean = Table::lean();

    assert_eq!(lean.replacement("to").as_deref(), Some("→"));
    assert_eq!(lean.replacement("top").as_deref(), Some("⊤"));
    assert_eq!(lean.replacement("alp").as_deref(), Some("α"));
}

#[test]
fn keys_of_one_length_are_broken_by_table_order() {
    let table = table(&[("ab", "first"), ("ac", "second")]);

    assert_eq!(table.replacement("a").as_deref(), Some("first"));
}

#[test]
fn text_beginning_no_key_turns_its_longest_prefix_that_does_and_keeps_the_rest() {
    let lean = Table::lean();

    assert_eq!(lean.replacement("alp7").as_deref(), Some("α7"));
    assert_eq!(lean.replacement("alp77").as_deref(), Some("α77"));
    assert_eq!(lean.replacement(""), None);
}

#[test]
fn a_key_is_unique_and_complete_only_when_it_begins_no_longer_key() {
    let lean = Table::lean();

    assert!(lean.is_unique_and_complete("alpha"));
    assert!(!lean.is_unique_and_complete("sigma"), "`sigmaobj` begins with it");
    assert!(!lean.is_unique_and_complete("alp"), "not itself a key");
}

#[test]
fn an_extra_entry_goes_last_and_an_override_keeps_its_place() {
    let mut table = table(&[("ab", "first"), ("ac", "second")]);

    table.extend([("ab".to_string(), "replaced".to_string()), ("ad".to_string(), "x".to_string())]);

    assert_eq!(table.replacement("a").as_deref(), Some("replaced"));
    assert_eq!(table.symbol("ad"), Some("x"));
}
