use super::*;

fn entry(id: &str, title: &str) -> ActionEntry {
    described(id, title, "")
}

fn described(id: &str, title: &str, description: &str) -> ActionEntry {
    ActionEntry::new(id, title.into(), "test".into(), None, [description, ""])
}

fn ranked<'a>(actions: &'a [ActionEntry], query: &str) -> Vec<&'a str> {
    rank(actions, query).into_iter().map(|index| actions[index].id.as_str()).collect()
}

#[test]
fn an_empty_query_lists_every_action_by_id() {
    let actions = [entry("core.undo", "Undo"), entry("core.save", "Save")];

    assert_eq!(ranked(&actions, ""), ["core.save", "core.undo"]);
}

#[test]
fn a_query_matches_an_action_by_its_title_or_its_id() {
    let actions = [
        entry("core.save_buffer", "Write File"),
        entry("git.blame", "Toggle Annotations"),
        entry("core.undo", "Undo"),
    ];

    assert_eq!(ranked(&actions, "write"), ["core.save_buffer"]);
    assert_eq!(ranked(&actions, "blame"), ["git.blame"]);
}

#[test]
fn a_query_matches_fuzzily_and_the_closest_match_comes_first() {
    let actions = [
        entry("core.cancel_long_search", "Cancel Long Search"),
        entry("core.undo", "Undo"),
        entry("core.close_window", "Close Window"),
    ];

    assert_eq!(ranked(&actions, "close"), ["core.close_window", "core.cancel_long_search"]);
}

#[test]
fn a_parameter_name_finds_its_action_through_its_usage() {
    let usage = "core.resize --columns <COLUMNS>";
    let resize = ActionEntry::new("core.resize", "Resize".into(), "test".into(), None, ["", usage]);
    let actions = [resize, entry("core.undo", "Undo")];

    assert_eq!(ranked(&actions, "columns"), ["core.resize"]);
}

#[test]
fn a_query_matches_whatever_its_case() {
    let actions = [entry("core.save_buffer", "Write File"), entry("core.undo", "Undo")];

    assert_eq!(ranked(&actions, "WRITE"), ["core.save_buffer"]);
    assert_eq!(ranked(&actions, "Undo"), ["core.undo"]);
}

#[test]
fn a_query_of_several_words_may_match_across_id_and_title() {
    let actions = [
        entry("git.blame", "Toggle Annotations"),
        entry("git.toggle_staged", "Show Staged"),
        entry("core.toggle_wrap", "Toggle Wrap"),
    ];

    assert_eq!(ranked(&actions, "git annotations"), ["git.blame"]);
}

#[test]
fn a_query_is_matched_literally_rather_than_as_operators() {
    let actions = [entry("core.not", "Not"), entry("core.save", "Save !important")];

    assert_eq!(ranked(&actions, "!not"), Vec::<&str>::new());
    assert_eq!(ranked(&actions, "!imp"), ["core.save"]);
}

#[test]
fn an_action_matched_only_by_its_description_comes_after_one_matched_by_title() {
    let actions = [
        described("core.reflow", "Reflow", "Wrap the paragraph at the text width."),
        entry("core.toggle_wrap", "Toggle Wrap"),
    ];

    assert_eq!(ranked(&actions, "wrap"), ["core.toggle_wrap", "core.reflow"]);
}
