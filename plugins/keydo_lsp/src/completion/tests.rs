use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::BufferOpened;
use keydo_core::indent::IndentWidth;
use keydo_core::indent::TabWidth;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::selection::Selection;
use keydo_core::theme::TERMINAL;
use keydo_core::theme::Theme;
use keydo_core::theme::ui;
use keydo_core::transaction::Transaction;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowOpened;
use keydo_types::BufferId;
use ropey::Rope;
use serde_json::json;

use super::*;
use crate::servers::OnAnswer;
use crate::servers::Outbound;
use crate::tests;
use crate::tests::sync::Serving;

const WINDOW: WindowId = WindowId::new(3);
const OTHER_WINDOW: WindowId = WindowId::new(2);
const BUFFER: BufferId = BufferId::new(1);

const SPACES: Indentation = Indentation::spaces(IndentWidth::new(4).expect("1 to 16"));

fn completing_server() -> crate::servers::status::ServerKey {
    crate::servers::status::ServerKey {
        name: "rust-analyzer".into(),
        root: std::path::PathBuf::from("/work"),
    }
}

/// The same server as it is shared by the items it offers.
fn offering_server() -> Arc<ServerKey> {
    Arc::new(completing_server())
}

/// A plugin that tracks one buffer against one server that offers completion.
fn plugin_completing(buffer_id: BufferId) -> LspPlugin {
    let attached = completing_server();
    let mut plugin = LspPlugin::default();
    let path = std::path::PathBuf::from("/work/a.rs");
    plugin.tracked.insert(
        buffer_id,
        crate::TrackedBuffer {
            uri: crate::wire::uri::from_path(&path),
            path,
            language_id: "rust".into(),
            servers: vec![attached.clone()],
        },
    );
    plugin
        .capabilities
        .insert(attached, Capabilities { completion: true, ..Capabilities::default() });
    plugin
}

/// One inserted character in window 3, typed in insert or written some other way.
fn one_character(buffer_id: BufferId, typed: bool) -> BufferEdit {
    let typed_in = typed.then(|| ModeId::new("test.insert"));
    let start = Rope::from_str("let tot\n");
    let txn = Transaction::change(&start, [(7, 7, Some("a".into()))].into_iter());
    BufferEdit::new(buffer_id, txn.changes().clone(), 1, Some(WINDOW), typed_in)
}

/// `edit` as made by `window` and producing `version`.
fn authored(window: Option<WindowId>, version: u64) -> BufferEdit {
    let edit = one_character(BUFFER, false);
    BufferEdit::new(edit.buffer_id, edit.changes, version, window, None)
}

#[test]
fn only_another_authors_edit_since_the_list_was_asked_for_counts_as_elsewhere() {
    let mut plugin = plugin_completing(BUFFER);
    let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 4 };
    plugin.note_author(&authored(Some(OTHER_WINDOW), 4));
    plugin.note_author(&authored(None, 3));
    plugin.note_author(&authored(Some(WINDOW), 6));
    assert!(!plugin.edited_elsewhere(asked, WINDOW), "its own typing, and others' from before");

    plugin.note_author(&authored(None, 7));
    assert!(plugin.edited_elsewhere(asked, WINDOW), "a server edit since");
    assert!(
        !plugin.edited_elsewhere(Origin { buffer_id: BufferId::new(2), ..asked }, WINDOW),
        "another buffer's edits say nothing about this one"
    );

    let mut plugin = plugin_completing(BUFFER);
    plugin.note_author(&authored(Some(OTHER_WINDOW), 5));
    assert!(plugin.edited_elsewhere(asked, WINDOW), "another window's edit since");
}

#[test]
fn a_character_the_user_typed_opens_a_list() {
    let buffer_id = BUFFER;
    let plugin = plugin_completing(buffer_id);
    assert!(plugin.worth_completing(&one_character(buffer_id, true)));
}

#[test]
fn a_character_an_action_inserted_does_not() {
    let buffer_id = BUFFER;
    let plugin = plugin_completing(buffer_id);
    assert!(
        !plugin.worth_completing(&one_character(buffer_id, false)),
        "helix `r`, a paste and an undo all have this shape"
    );
}

fn at(line: u32, character: u32) -> Position {
    Position { line, character }
}

fn range(start: Position, end: Position) -> Range {
    Range { start, end }
}

/// `println` offered for `pri` on line 3, with a `use` on line 0 to go with it.
fn println_item() -> Item {
    Item {
        server: offering_server(),
        label: "println".into(),
        filter: "println".into(),
        detail: None,
        kind: None,
        label_detail: None,
        range: Some(range(at(3, 4), at(3, 7))),
        text: "println".into(),
        snippet: false,
        additional: vec![
            TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use io;\n".into() },
            TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() },
        ],
        edits_left_out: false,
        indenting: Indenting::AsIs,
        documentation: None,
        resolve: None,
        preselect: false,
    }
}

#[test]
fn a_fresh_item_goes_where_the_server_said_with_everything_it_brings() {
    let edits = edits_for(&println_item(), range(at(3, 4), at(3, 7)), true, "", SPACES);

    assert_eq!(edits.len(), 3);
    assert_eq!(edits[2].range, range(at(3, 4), at(3, 7)));
}

#[test]
fn an_item_the_buffer_has_moved_past_replaces_the_name_as_typed_now() {
    // `prin` typed since the answer: the server's 4..7 would leave the `n` behind.
    let edits = edits_for(&println_item(), range(at(3, 4), at(3, 8)), false, "", SPACES);

    let texts: Vec<&str> = edits.iter().map(|edit| edit.new_text.as_str()).collect();
    assert_eq!(texts, ["use io;\n", "println"], "an edit after the name may have moved");
    assert_eq!(edits[1].range, range(at(3, 4), at(3, 8)));
}

#[test]
fn a_stale_item_that_starts_before_the_name_still_replaces_from_there() {
    // A postfix `x.match` item covers `x.` as well as the typed `ma`.
    let item = Item { range: Some(range(at(3, 0), at(3, 4))), ..println_item() };

    let edits = edits_for(&item, range(at(3, 2), at(3, 5)), false, "", SPACES);

    assert_eq!(edits.last().expect("the item").range, range(at(3, 0), at(3, 5)));
    assert_eq!(edits.len(), 2, "the `use` above survives, the edit after the name does not");
}

#[test]
fn items_are_adjusted_unless_the_server_says_as_is() {
    let result = json!([
        { "label": "plain" },
        { "label": "adjusted", "insertTextMode": 2 },
        { "label": "as is", "insertTextMode": 1 },
    ]);
    let adjusts: Vec<(String, bool)> = items_of(result, &offering_server(), false)
        .into_iter()
        .map(|item| (item.label, item.indenting == Indenting::Adjusted))
        .collect();
    assert_eq!(
        adjusts,
        [("adjusted".into(), true), ("as is".into(), false), ("plain".into(), true)]
    );
}

#[test]
fn an_item_asking_to_adjust_indentation_takes_the_lines_indentation() {
    let text = "match x {\n    _ => {}\n}".to_string();
    let adjusted = Item { text: text.clone(), indenting: Indenting::Adjusted, ..println_item() };
    let as_is = Item { text: text.clone(), ..println_item() };

    let new_text = |item: &Item| {
        edits_for(item, range(at(3, 4), at(3, 7)), true, "\t  ", SPACES).pop().unwrap().new_text
    };
    assert_eq!(new_text(&adjusted), "match x {\n\t      _ => {}\n\t  }");
    let tabs = Indentation::tabs(TabWidth::new(4).unwrap());
    let tabbed = edits_for(&adjusted, range(at(3, 4), at(3, 7)), true, "\t", tabs);
    assert_eq!(
        tabbed.last().unwrap().new_text,
        "match x {\n\t\t_ => {}\n\t}",
        "its own indentation in the buffer's style"
    );
    assert_eq!(new_text(&as_is), text, "as is when the server says so");
}

#[test]
fn an_item_with_no_range_replaces_the_name() {
    let item = Item { range: None, ..println_item() };

    assert_eq!(
        edits_for(&item, range(at(3, 4), at(3, 7)), true, "", SPACES)[2].range.start,
        at(3, 4)
    );
}

#[test]
fn a_new_answer_keeps_the_row_that_was_chosen() {
    let items = labelled(&["print", "println", "prinln"]);
    let chosen = |label: &str| Item { label: label.into(), ..println_item() };
    let elsewhere = Item { server: Arc::new(crate::tests::key("other")), ..chosen("println") };

    assert_eq!(reselect(&items, Some(&chosen("println"))), 1);
    assert_eq!(reselect(&items, Some(&chosen("gone"))), 0, "the top once it is not offered");
    assert_eq!(reselect(&items, Some(&elsewhere)), 0, "another server's row of that name");
    assert_eq!(reselect(&items, None), 0);
}

#[test]
fn the_list_lives_as_long_as_the_name_under_the_cursor() {
    let rope = Rope::from_str("let total = 1;\n");
    let text = rope.slice(..);
    // `total` runs 4..9.
    assert!(cursor_still_in_name(text, 4, 9), "at the end of the name");
    assert!(cursor_still_in_name(text, 4, 6), "part way through it");
    assert!(cursor_still_in_name(text, 4, 4), "at its start");
    assert!(!cursor_still_in_name(text, 4, 3), "moved before it");
    assert!(!cursor_still_in_name(text, 4, 10), "moved past the space after it");
    assert!(!cursor_still_in_name(text, 4, 999), "past the end of the buffer");
}

#[test]
fn an_item_says_what_it_is_and_what_to_type() {
    let result = json!([{
        "label": "push",
        "kind": 2,
        "detail": "fn(&mut self, value: T)",
        "insertText": "push",
    }]);

    let items = items_of(result, &offering_server(), false);

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "push");
    assert_eq!(items[0].text, "push");
    assert_eq!(items[0].detail.as_deref(), Some("fn(&mut self, value: T)"));
}

#[test]
fn an_items_documentation_is_read_as_plain_or_markup() {
    let result = json!([
        { "label": "push", "documentation": "Appends.", "additionalTextEdits": [] },
        {
            "label": "pop",
            "documentation": { "kind": "markdown", "value": "Removes the last." },
            "additionalTextEdits": [],
        },
    ]);

    let items = items_of(result, &offering_server(), true);

    let documentation = |label: &str| {
        let item = items.iter().find(|item| item.label == label).expect("offered");
        item.documentation.clone()
    };
    assert_eq!(documentation("push").as_deref(), Some("Appends\\."), "escaped as markdown");
    assert_eq!(documentation("pop").as_deref(), Some("Removes the last."));
    assert!(items.iter().all(|item| item.resolve.is_none()), "nothing left to ask for");
}

#[test]
fn an_item_whose_extra_edits_are_null_has_them_resolved_on_accept() {
    let result = json!([{ "label": "HashMap", "additionalTextEdits": null }]);

    let items = items_of(result, &offering_server(), true);

    assert!(imports_left_out(&items[0]).is_some());
}

#[test]
fn an_item_without_documentation_is_kept_to_ask_for_it() {
    let result = json!([{ "label": "push", "additionalTextEdits": [] }]);

    let items = items_of(result.clone(), &offering_server(), true);

    assert!(items[0].resolve.is_some(), "its documentation is left to ask for");
    assert!(items_of(result, &offering_server(), false)[0].resolve.is_none());
}

#[test]
fn an_item_with_an_unreadable_extra_edit_is_not_offered() {
    let good = json!({
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "newText": "use std::io;\n",
    });
    let result = json!([
        { "label": "stdin", "additionalTextEdits": [good.clone(), { "range": 7 }] },
        { "label": "stdout", "additionalTextEdits": [good] },
    ]);

    let labels: Vec<String> =
        items_of(result, &offering_server(), false).into_iter().map(|item| item.label).collect();

    assert_eq!(labels, ["stdout"]);
}

/// A list and a bare array are the same thing to a reader.
#[test]
fn a_completion_list_is_read_like_an_array() {
    let result = json!({ "isIncomplete": true, "items": [{ "label": "one" }] });

    assert_eq!(items_of(result, &offering_server(), false)[0].label, "one");
}

/// The range is what makes a completion replace the half-typed word rather than land next
/// to it.
#[test]
fn a_text_edit_says_what_it_replaces() {
    let result = json!([{
        "label": "println!",
        "textEdit": {
            "range": {
                "start": { "line": 3, "character": 4 },
                "end": { "line": 3, "character": 7 },
            },
            "newText": "println!",
        },
    }]);

    let range = items_of(result, &offering_server(), false)[0].range.expect("a range");

    assert_eq!((range.start.character, range.end.character), (4, 7));
}

#[test]
fn the_edits_that_come_with_it_are_kept() {
    let result = json!([{
        "label": "HashMap",
        "additionalTextEdits": [{
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 0 },
            },
            "newText": "use std::collections::HashMap;\n",
        }],
    }]);

    let item = &items_of(result, &offering_server(), false)[0];

    assert_eq!(item.additional.len(), 1);
    assert!(item.additional[0].new_text.contains("HashMap"));
}

#[test]
fn a_snippet_is_kept_whole_for_the_editor_to_fill_in() {
    let result = json!([{
        "label": "map",
        "insertText": "map(|${1:x}| $0)",
        "insertTextFormat": 2,
    }]);

    let item = &items_of(result, &offering_server(), false)[0];

    assert_eq!(item.text, "map(|${1:x}| $0)");
    assert!(item.snippet);
}

/// Only a snippet is read as one. A plain item containing a dollar is text.
#[test]
fn plain_text_is_not_read_as_a_snippet() {
    let result = json!([{ "label": "price", "insertText": "$total", "insertTextFormat": 1 }]);

    assert_eq!(items_of(result, &offering_server(), false)[0].text, "$total");
}

#[test]
fn an_item_with_nothing_to_show_is_not_offered() {
    let result = json!([{ "label": "  " }, { "kind": 1 }, { "label": "real" }]);

    let labels: Vec<String> =
        items_of(result, &offering_server(), false).into_iter().map(|i| i.label).collect();

    assert_eq!(labels, ["real"]);
}

/// An item as a server sent it, with nothing but its label.
fn sent(label: &str) -> CompletionItem {
    CompletionItem { label: label.into(), ..CompletionItem::default() }
}

fn labelled(labels: &[&str]) -> Vec<Item> {
    labels
        .iter()
        .map(|label| Item {
            server: offering_server(),
            label: (*label).into(),
            filter: (*label).into(),
            detail: None,
            kind: None,
            label_detail: None,
            range: None,
            text: (*label).into(),
            snippet: false,
            additional: Vec::new(),
            edits_left_out: false,
            indenting: Indenting::AsIs,
            documentation: None,
            resolve: None,
            preselect: false,
        })
        .collect()
}

/// The labels of `items` that `typed` matches, best first, as one server's list ranks them.
fn matched(items: &[Item], typed: &str) -> Vec<String> {
    let mut ranked = matching(items, typed);
    ranked.sort_by_key(|&(fit, index)| fit.rank(0, index));
    ranked.into_iter().map(|(_, index)| items[index].label.clone()).collect()
}

/// rust-analyzer answers `config.` with every member; the typed letters must narrow it.
#[test]
fn the_letters_typed_since_narrow_the_list() {
    let items = labelled(&["name", "count", "describe", "into"]);

    assert_eq!(matched(&items, "de"), ["describe"]);
}

#[test]
fn a_prefix_beats_a_match_further_in() {
    let items = labelled(&["undo", "download"]);

    assert_eq!(matched(&items, "do"), ["download", "undo"]);
}

#[test]
fn the_servers_pick_goes_above_what_matches_as_well() {
    let mut items = labelled(&["lock", "log"]);
    items[1].preselect = true;

    assert_eq!(matched(&items, "lo"), ["log", "lock"]);
}

#[test]
fn with_nothing_typed_the_servers_order_stands() {
    let items = labelled(&["BTreeMap", "Bound", "HashMap"]);

    assert_eq!(matched(&items, ""), ["BTreeMap", "Bound", "HashMap"]);
}

#[test]
fn of_equal_matches_the_shorter_comes_first() {
    let items = labelled(&["sort_by_cached_key", "sort_by", "sort"]);

    assert_eq!(matched(&items, "sor"), ["sort", "sort_by", "sort_by_cached_key"]);
}

/// rust-analyzer picks `split_off` for `numbers.`, and `it` is typed reaching for `iter`.
#[test]
fn a_pick_stays_below_what_matches_the_letters_better() {
    let mut items = labelled(&["split_off", "iter"]);
    items[0].preselect = true;

    assert_eq!(matched(&items, "it"), ["iter", "split_off"]);
}

/// `beta` barely matches `a`, and a pick is no reason to show it above real matches.
#[test]
fn a_pick_that_barely_matches_stays_below_what_matches_well() {
    let mut items = labelled(&["beta", "alpha"]);
    items[0].preselect = true;

    assert_eq!(matched(&items, "a"), ["alpha", "beta"]);
}

/// rust-analyzer ranks by `sortText`, and the order it sends items in is not that.
#[test]
fn a_servers_items_are_in_its_sort_text_order() {
    let result = json!([
        { "label": "zebra", "sortText": "1" },
        { "label": "apple", "sortText": "3" },
        { "label": "mango", "sortText": "2" },
        { "label": "banana" },
    ]);

    let labels: Vec<String> =
        items_of(result, &offering_server(), false).into_iter().map(|i| i.label).collect();

    assert_eq!(labels, ["zebra", "mango", "apple", "banana"], "no sortText sorts by label");
}

#[test]
fn a_preselected_item_says_so() {
    let result = json!([{ "label": "log", "preselect": true }, { "label": "lock" }]);

    let items = items_of(result, &offering_server(), false);

    assert!(items.iter().find(|i| i.label == "log").expect("offered").preselect);
    assert!(!items.iter().find(|i| i.label == "lock").expect("offered").preselect);
}

/// Letters in order, not all together: what lets `snp` reach `set_name_prefix`.
#[test]
fn scattered_letters_still_reach_a_name() {
    assert_eq!(matched(&labelled(&["set_name_prefix", "other"]), "snp"), ["set_name_prefix"]);
}

#[test]
fn matching_ignores_case() {
    assert_eq!(matched(&labelled(&["HashMap"]), "hash").len(), 1);
    assert_eq!(matched(&labelled(&["hashmap"]), "HASH").len(), 1);
}

/// The server's order is its ranking, kept for everything the typing does not separate.
#[test]
fn items_the_typing_does_not_separate_keep_the_servers_order() {
    assert_eq!(
        matched(&labelled(&["alpha", "beta", "gamma"]), "a"),
        ["alpha", "beta", "gamma"],
        "all match; none of them by prefix except the first"
    );
}

#[test]
fn nothing_typed_is_the_whole_list() {
    assert_eq!(matched(&labelled(&["a", "b"]), "").len(), 2);
}

/// A server that wants something matched differently from how it is shown says so, and
/// `into(as Into)` is meant to be reached by typing `into`.
#[test]
fn a_server_can_say_what_to_match_against() {
    let result = json!([{ "label": "into(as Into)", "filterText": "into" }]);

    let items = items_of(result, &offering_server(), false);

    assert_eq!(matched(&items, "int"), ["into(as Into)"]);
}

#[test]
fn the_typed_letters_are_the_name_being_written() {
    assert_eq!(typed_prefix("    config.desc"), "desc");
    assert_eq!(typed_prefix("    config."), "");
    assert_eq!(typed_prefix("let x = foo_bar"), "foo_bar");
    assert_eq!(typed_prefix(""), "");
}

#[test]
fn nothing_to_offer_is_not_an_error() {
    assert!(items_of(Value::Null, &offering_server(), false).is_empty());
    assert!(items_of(json!([]), &offering_server(), false).is_empty());
    assert!(
        items_of(json!({ "isIncomplete": false, "items": [] }), &offering_server(), false)
            .is_empty()
    );
}

#[test]
fn an_item_that_left_its_extra_edits_out_is_resolved_by_the_server_that_sent_it() {
    let server = offering_server();
    let offered = json!({ "label": "HashMap", "data": { "imports": ["std::collections"] } });
    let result = json!([offered.clone(), { "label": "Vec", "additionalTextEdits": [] }]);

    let items = items_of(result, &server, true);

    assert_eq!(items[0].server, server, "resolved by the server that sent it");
    let sent_back = imports_left_out(&items[0]).map(|item| json!(*item));
    assert_eq!(sent_back, Some(offered), "sent back as it came");
    assert_eq!(imports_left_out(&items[1]), None, "it sent its extra edits, even if none");
}

#[test]
fn nothing_is_resolved_from_a_server_that_did_not_say_it_resolves() {
    let result = json!([{ "label": "HashMap", "data": { "imports": [] } }]);

    assert_eq!(items_of(result, &offering_server(), false)[0].resolve, None);
}

#[test]
fn a_resolve_answer_brings_the_extra_edits_the_server_filled_in() {
    let answer = json!({
        "label": "HashMap",
        "additionalTextEdits": [{
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
            "newText": "use std::collections::HashMap;\n",
        }],
    });

    let edits = extra_edits_of(answer).expect("readable");

    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].new_text, "use std::collections::HashMap;\n");
    assert_eq!(extra_edits_of(json!({ "label": "Vec" })), Ok(Vec::new()), "none to add");
}

#[test]
fn a_resolve_answer_with_an_unreadable_extra_edit_is_refused() {
    let answer = json!({ "label": "HashMap", "additionalTextEdits": [{ "newText": "x" }] });

    assert!(extra_edits_of(answer).is_err());
}

#[test]
fn only_extra_edits_ending_before_the_name_land_after_it_went_in() {
    let above = TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use a;\n".into() };
    let touching = TextEdit { range: range(at(3, 0), at(3, 4)), new_text: "b".into() };
    let after = TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() };

    let kept = landing_before(&[above.clone(), touching.clone(), after], at(3, 4));

    assert_eq!(kept, [above, touching], "up to and including the name's start");
}

/// A server that only says where to put it, without text, means the label.
#[test]
fn an_item_with_no_insert_text_types_its_label() {
    let result = json!([{ "label": "value" }]);

    assert_eq!(items_of(result, &offering_server(), false)[0].text, "value");
}

/// A list of `labels` from the stage's server, none of them documented, open over the editor.
fn listing(serving: &mut Serving, labels: &[&str]) {
    listing_from(serving, 0, labels);
}

/// As [`listing`], for the name starting at `start`.
fn listing_from(serving: &mut Serving, start: usize, labels: &[&str]) {
    let server = Arc::new(serving.server.clone());
    let items: Vec<Item> = labels
        .iter()
        .map(|label| Item {
            server: Arc::clone(&server),
            label: (*label).into(),
            filter: (*label).into(),
            detail: None,
            kind: None,
            label_detail: None,
            range: None,
            text: (*label).into(),
            snippet: false,
            additional: Vec::new(),
            edits_left_out: false,
            indenting: Indenting::AsIs,
            documentation: None,
            resolve: Some(Arc::new(sent(label))),
            preselect: false,
        })
        .collect();
    let asked = serving.stage.read_only(Origin::active).unwrap();
    let bucket = panel::Bucket { server, order: 0, items: items.into(), asked };
    serving.stage.handle(|ctx| {
        let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
        panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, start, ""));
    });
    serving.pump();
}

/// The column `needle` is drawn from on `row`.
fn column(row: &str, needle: &str) -> Option<usize> {
    row.find(needle).map(|at| row[..at].chars().count())
}

#[tokio::test]
async fn the_list_lines_its_labels_up_under_the_name_being_completed() {
    let text = "fn main() {\n    let x = f(val\n}\n";
    let start = text.find("val").expect("the name");
    let mut serving = Serving::new(text);
    serving.stage.act::<Editor, _>(|editor, _| {
        editor.set_selection(Selection::point(start + 3));
    });
    listing_from(&mut serving, start, &["value", "valid"]);

    let rows = serving.stage.draw();

    let line = rows.iter().position(|row| row.contains("f(val")).expect("the line");
    let first = line + 1 + usize::from(PopupFrame::BORDER);
    let name = column(&rows[line], "val").expect("the name");
    assert_eq!(column(&rows[first], "value"), Some(name), "below the line");
    assert_eq!(column(&rows[first + 1], "valid"), Some(name));
}

#[tokio::test]
async fn the_list_is_filled_with_the_menus_color() {
    let [popup, menu] = [Color::Rgb(1, 0, 0), Color::Rgb(2, 0, 0)];
    let mut serving = Serving::with_catalogs("fn main() {}\n", |catalogs| {
        catalogs.catalog_mut().set(
            Theme::new(TERMINAL)
                .with([(ui::POPUP, Style::new().bg(popup)), (ui::MENU, Style::new().bg(menu))]),
        );
    });
    listing_from(&mut serving, 0, &["value", "valid"]);

    let (cells, _) = serving.stage.draw_cells();

    let filled = |color| cells.content.iter().filter(|cell| cell.bg == color).count();
    assert!(filled(menu) > 0, "the list is drawn");
    assert_eq!(filled(popup), 0, "and nothing shows beside it");
}

#[tokio::test]
async fn typing_more_of_the_name_leaves_the_list_where_it_is() {
    let text = "fn main() {\n    let x = f(val\n}\n";
    let start = text.find("val").expect("the name");
    let mut serving = Serving::new(text);
    serving.stage.act::<Editor, _>(|editor, _| {
        editor.set_selection(Selection::point(start + 3));
    });
    listing_from(&mut serving, start, &["value"]);
    let before = serving.stage.draw();

    serving.stage.type_text("u");
    let after = serving.stage.draw();

    let line = after.iter().position(|row| row.contains("f(valu")).expect("the line");
    let first = line + 1 + usize::from(PopupFrame::BORDER);
    assert_eq!(column(&after[first], "value"), column(&before[first], "value"));
    assert_eq!(column(&after[first], "value"), column(&after[line], "valu"));
}

/// Moves the open list's choice by `by` rows, and hands the plugin what that fired.
fn choose(serving: &mut Serving, by: isize) {
    let list = serving.stage.read_only(open_list).expect("a list");
    serving.stage.act_on(list, |list, _| list.step(by));
    serving.pump();
}

/// The resolve requests and cancels sent, as the items asked about and the ids taken back.
fn traffic(serving: &mut Serving) -> (Vec<(String, OnAnswer)>, Vec<i64>) {
    let (mut asked, mut cancelled) = (Vec::new(), Vec::new());
    for outbound in tests::sent(&mut serving.received) {
        match outbound {
            Outbound::Request { method, params, reply, .. }
                if method == "completionItem/resolve" =>
            {
                asked.push((params["label"].as_str().expect("a label").to_string(), reply));
            }
            Outbound::Cancel { id } => cancelled.push(id),
            _ => {}
        }
    }
    (asked, cancelled)
}

fn shown(serving: &mut Serving) -> Option<String> {
    serving.stage.read_only(|ctx| {
        let (_, list) = ctx.read_all::<panel::CompletionPanel>().next()?;
        list.documentation().map(str::to_string)
    })
}

#[tokio::test]
async fn accepting_a_snippet_hands_the_editor_its_text_as_a_snippet() {
    let mut serving = Serving::new("fn main() {}\n");
    serving.deliver::<BufferOpened>(serving.buffer_id());
    let item = Item {
        snippet: true,
        text: "push(${1:value})".into(),
        resolve: None,
        ..labelled(&["push"]).remove(0)
    };
    let item = Item { server: Arc::new(serving.server.clone()), ..item };
    let asked = serving.stage.read_only(Origin::active).unwrap();
    let bucket = panel::Bucket {
        server: Arc::clone(&item.server),
        order: 0,
        items: vec![item].into(),
        asked,
    };
    serving.stage.handle(|ctx| {
        let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
        panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, 0, ""));
    });

    let plugin = serving.plugged.plugin();
    serving.stage.handle(|ctx| plugin.accept_completion(&(), ctx)).expect("accepted");

    let snippets: Vec<bool> = serving
        .actions()
        .iter()
        .filter_map(|invocation| invocation.params_of::<apply::ApplyEdits>())
        .map(|args| args.snippet)
        .collect();
    assert_eq!(snippets, [true]);
}

#[tokio::test]
async fn neither_an_old_completion_nor_its_deferred_import_edits_a_new_path() {
    let mut serving = Serving::new("fn main() {}\n");
    let id = serving.buffer_id();
    serving.deliver::<BufferOpened>(id);
    serving.deliver::<WindowOpened>(());
    listing(&mut serving, &["push"]);
    assert!(serving.stage.read_only(open_list).is_some());
    let asked = serving.stage.read_only(Origin::active).unwrap();
    let item = labelled(&["push"]).remove(0);
    let import = ResolvedImports {
        accepted: asked,
        name_start: at(0, 0),
        edits: vec![TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use a;\n".into() }],
    };
    serving.save_as("new.rs");
    assert!(serving.stage.read_only(open_list).is_none());

    let plugin = serving.plugged.plugin();
    serving.stage.handle(|ctx| {
        assert!(plugin.insert_completion(&item, asked, "", ctx).unwrap().is_none());
        plugin.on_completion_imports_resolved(&import, ctx).unwrap();
    });
    assert!(serving.actions().is_empty());
}

#[tokio::test]
async fn the_chosen_item_is_asked_about_and_its_answer_shown_beside_the_list() {
    let mut serving = Serving::new("fn main() {}\n");
    listing(&mut serving, &["push", "peek"]);

    let (mut asked, _) = traffic(&mut serving);
    let (label, reply) = asked.pop().expect("a question");
    assert_eq!(label, "push", "the first row");
    let documentation = json!({ "kind": "markdown", "value": "Appends." });
    reply(Ok(json!({ "label": "push", "documentation": documentation })));
    serving.pump();

    assert_eq!(shown(&mut serving).as_deref(), Some("Appends."));
}

/// A list of `labels`, each documented with `documentation`, with its documentation widget.
fn documented_listing(serving: &mut Serving, labels: &[&str], documentation: &str) {
    let server = Arc::new(serving.server.clone());
    let items: Vec<Item> = labels
        .iter()
        .map(|label| Item {
            server: Arc::clone(&server),
            label: (*label).into(),
            filter: (*label).into(),
            detail: None,
            kind: None,
            label_detail: None,
            range: None,
            text: (*label).into(),
            snippet: false,
            additional: Vec::new(),
            edits_left_out: false,
            indenting: Indenting::AsIs,
            documentation: Some(documentation.into()),
            resolve: None,
            preselect: false,
        })
        .collect();
    let asked = serving.stage.read_only(Origin::active).unwrap();
    let bucket = panel::Bucket { server, order: 0, items: items.into(), asked };
    serving.stage.handle(|ctx| {
        let editor = ctx.focused_widget().typed::<Editor>().expect("the editor");
        panel::mount(ctx, editor, panel::CompletionPanel::new(bucket, 0, ""));
    });
    serving.pump();
}

/// Runs the list's action that scrolls its documentation down.
fn scroll_docs_down(serving: &mut Serving) {
    let list = serving.stage.read_only(open_list).expect("a list");
    let scrolled = serving.stage.act_on(list, |list, ctx| list.scroll_documentation_down(&(), ctx));
    assert!(scrolled.is_ok());
}

#[tokio::test]
async fn the_documentation_comes_down_with_its_list() {
    let mut serving = Serving::new("fn main() {}\n");
    documented_listing(&mut serving, &["push"], "Appends.");
    let docs = |serving: &Serving| {
        serving.stage.read_only(|ctx| ctx.read_all::<panel::CompletionDocs>().count())
    };
    assert_eq!(docs(&serving), 1, "mounted with the list");

    let list = serving.stage.read_only(open_list).expect("a list");
    serving.stage.handle(|ctx| ctx.remove_widget(list));

    assert_eq!(docs(&serving), 0);
}

#[tokio::test]
async fn the_chosen_items_documentation_is_drawn_beside_the_list() {
    let mut serving = Serving::new("fn main() {}\n");
    documented_listing(&mut serving, &["push"], "Appends.");

    let rows = serving.stage.draw();

    let label = rows.iter().position(|row| row.contains("push")).expect("the list");
    let docs = column(&rows[label], "Appends.").expect("on the list's first row");
    assert!(docs > column(&rows[label], "push").expect("the label"), "to its right");
}

#[tokio::test]
async fn the_documentation_scrolls_and_starts_another_item_from_the_top() {
    let lines: Vec<String> = (0..40).map(|n| format!("line {n}")).collect();
    let mut serving = Serving::new("fn main() {}\n");
    documented_listing(&mut serving, &["push", "peek"], &lines.join("\n\n"));
    let top = |serving: &mut Serving| serving.stage.draw().iter().any(|row| row.contains("line 0"));
    assert!(top(&mut serving));

    scroll_docs_down(&mut serving);
    assert!(!top(&mut serving), "scrolled past its first line");

    choose(&mut serving, 1);
    assert!(top(&mut serving), "the next item's from the top");
}

#[tokio::test]
async fn choosing_another_item_takes_back_the_question_and_coming_back_asks_again() {
    let mut serving = Serving::new("fn main() {}\n");
    listing(&mut serving, &["push", "peek"]);
    let (first, _) = traffic(&mut serving);

    choose(&mut serving, 1);
    let (second, cancelled) = traffic(&mut serving);
    assert_eq!(cancelled.len(), 1, "the first question taken back");
    assert_eq!(second.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["peek"]);
    for (_, reply) in first {
        reply(Err(RequestFailed::Cancelled));
    }
    serving.pump();
    choose(&mut serving, -1);

    let (third, _) = traffic(&mut serving);
    assert_eq!(third.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["push"]);
}

#[test]
fn documentation_is_kept_apart_for_items_that_share_a_label() {
    let overloads: Vec<Item> = ["fn(i32)", "fn(&str)"]
        .into_iter()
        .map(|detail| Item {
            detail: Some(detail.into()),
            resolve: Some(Arc::new(CompletionItem { detail: Some(detail.into()), ..sent("new") })),
            ..labelled(&["new"]).remove(0)
        })
        .collect();
    let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 0 };
    let bucket =
        panel::Bucket { server: offering_server(), order: 0, items: overloads.into(), asked };
    let mut list = panel::CompletionPanel::new(bucket, 0, "");
    let (key, _) = list.take_question().expect("asked");

    list.document(key, Some("From a number.".into()));
    list.step(1);

    assert_eq!(list.documentation(), None);
    assert!(list.take_question().is_some(), "the other overload is asked about");
}

#[tokio::test]
async fn closing_the_list_takes_back_the_question_about_its_item() {
    let mut serving = Serving::new("fn main() {}\n");
    listing(&mut serving, &["push"]);
    let (_, _) = traffic(&mut serving);
    let plugin = serving.plugged.plugin();
    serving.stage.handle(|ctx| plugin.close_completion(ctx));

    let (_, cancelled) = traffic(&mut serving);
    assert_eq!(cancelled.len(), 1);
}

#[tokio::test]
async fn an_answer_to_a_question_taken_back_is_not_shown() {
    let mut serving = Serving::new("fn main() {}\n");
    listing(&mut serving, &["push", "peek"]);
    let (mut first, _) = traffic(&mut serving);
    choose(&mut serving, 1);
    let _second = traffic(&mut serving);

    let (_, reply) = first.pop().expect("the first question");
    reply(Ok(json!({ "label": "push", "documentation": "Appends." })));
    serving.pump();
    choose(&mut serving, -1);

    assert_eq!(shown(&mut serving), None, "push's answer came after it was taken back");
}
