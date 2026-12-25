use keydo_snippet::session::Indenting;
use keydo_types::BufferId;

use super::*;
use crate::completion::Landing;
use crate::completion::landing;

const BUFFER: BufferId = BufferId::new(1);

fn full() -> Rect {
    Rect { x: 0, y: 0, width: 120, height: 40 }
}

/// Where the list and the documentation beside it go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    list: Rect,
    documentation: Option<Rect>,
}

impl CompletionPanel {
    /// Where the list goes and, as its documentation widget places it, what is beside it.
    fn lay_out(
        &self,
        main: Rect,
        cursor: Option<Position>,
        name: Option<Position>,
        language: Option<&str>,
    ) -> Layout {
        let list = self.list_area(main, std::iter::empty(), cursor, name);
        let documentation = self.documentation_beside(main, cursor, list, language);
        Layout { list, documentation }
    }
}

fn panel_of(count: usize) -> CompletionPanel {
    CompletionPanel::new(bucket(0, items(count), 0), 0, "")
}

fn items(count: usize) -> Vec<Item> {
    let labels: Vec<String> = (0..count).map(|n| format!("item{n}")).collect();
    offers(0, &labels.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The servers in configured order.
fn server(order: usize) -> Arc<ServerKey> {
    Arc::new(crate::tests::key(["first", "second"][order]))
}

/// What the `order`th server offers, labelled `labels`.
fn offers(order: usize, labels: &[&str]) -> Vec<Item> {
    labels
        .iter()
        .map(|label| Item {
            server: server(order),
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

/// The `order`th server's answer, measured against buffer 1 at `epoch`.
fn bucket(order: usize, items: Vec<Item>, epoch: u64) -> Bucket {
    Bucket {
        server: server(order),
        order,
        items: items.into(),
        asked: Origin { buffer_id: BUFFER, source_generation: 0, epoch },
    }
}

/// The rows, as their labels.
fn rows(panel: &CompletionPanel) -> Vec<&str> {
    panel.rows.iter().map(|&row| panel.item(row).label.as_str()).collect()
}

/// A list showing both servers' offers for the name at 4.
fn both_offering(first: &[&str], second: &[&str], typed: &str) -> CompletionPanel {
    let mut panel = CompletionPanel::new(bucket(0, offers(0, first), 1), 4, typed);
    panel.show(bucket(1, offers(1, second), 1), 4, typed);
    panel
}

#[test]
fn an_empty_panel_takes_no_room() {
    assert_eq!(panel_of(0).lay_out(full(), None, None, None).list.height, 0);
    assert_eq!(panel_of(0).window(MAX_ROWS).0.len(), 0);
}

#[test]
fn a_long_list_is_capped_at_what_fits() {
    let panel = panel_of(200);

    assert_eq!(
        panel.lay_out(full(), None, None, None).list.height,
        MAX_ROWS as u16 + PopupFrame::CHROME.height
    );
}

#[test]
fn the_visible_rows_follow_the_selection_down_a_long_list() {
    let mut panel = panel_of(50);
    panel.step(12);

    let (rows, cursor) = panel.window(MAX_ROWS);

    assert_eq!(rows.len(), MAX_ROWS);
    assert_eq!(rows[cursor].label, "item12", "the selected row is on screen");
}

#[test]
fn stepping_wraps_at_either_end() {
    let mut panel = panel_of(3);

    panel.step(-1);
    assert_eq!(panel.selected, 2, "up from the top is the bottom");
    panel.step(1);
    assert_eq!(panel.selected, 0, "and down from the bottom is the top");
}

#[test]
fn a_new_answer_keeps_the_chosen_row_where_it_went() {
    let mut panel = panel_of(3);
    panel.step(1);

    // item1 moves to the bottom, so falling back to the top would choose item2.
    let mut reordered = items(3);
    reordered.rotate_right(1);
    panel.show(bucket(0, reordered, 1), 0, "");

    assert_eq!(panel.chosen().expect("a row").0.label, "item1");
}

fn signed(label: &str, detail: &str) -> Option<String> {
    signature(&Item { detail: Some(detail.into()), ..offers(0, &[label]).remove(0) })
}

#[test]
fn a_signature_that_only_repeats_the_label_is_left_out() {
    assert_eq!(signed("BTreeSet", "BTreeSet<K, A>"), None);
    assert_eq!(signed("len()", "fn(&self) -> usize").as_deref(), Some("fn(&self) -> usize"));
}

#[test]
fn typing_more_of_the_name_chooses_the_best_match_again() {
    let mut panel = CompletionPanel::new(bucket(0, offers(0, &["split", "iter"]), 0), 0, "");
    panel.step(1);

    panel.show(bucket(0, offers(0, &["split", "iter"]), 1), 0, "it");

    assert_eq!(panel.chosen().expect("a row").0.label, "iter");
}

#[test]
fn an_empty_answer_from_one_server_leaves_the_others_offers() {
    let mut panel = both_offering(&["len"], &["length"], "le");

    panel.show(bucket(0, Vec::new(), 2), 4, "le");

    assert_eq!(rows(&panel), ["length"]);
}

#[test]
fn a_later_answer_replaces_only_its_own_servers_offers() {
    let mut panel = both_offering(&["len"], &["length"], "le");

    panel.show(bucket(1, offers(1, &["lens"]), 2), 4, "le");

    assert_eq!(rows(&panel), ["len", "lens"]);
}

/// A list of `count` items whose server sends their documentation on request.
fn undocumented(count: usize) -> CompletionPanel {
    CompletionPanel::new(bucket(0, sent_on_request(count), 0), 0, "")
}

fn sent_on_request(count: usize) -> Vec<Item> {
    items(count)
        .into_iter()
        .map(|item| {
            let sent = CompletionItem { label: item.label.clone(), ..CompletionItem::default() };
            Item { resolve: Some(Arc::new(sent)), ..item }
        })
        .collect()
}

/// The label the list asks about next, if it asks.
fn asks_about(list: &mut CompletionPanel) -> Option<String> {
    list.take_question().map(|(key, _)| key.label)
}

#[test]
fn an_item_is_asked_about_while_unanswered_and_not_already_being_asked() {
    let mut list = undocumented(3);

    assert_eq!(asks_about(&mut list).as_deref(), Some("item0"));
    assert_eq!(asks_about(&mut list), None, "already being asked");
    list.step(1);
    assert_eq!(asks_about(&mut list).as_deref(), Some("item1"));
    list.step(-1);

    assert_eq!(asks_about(&mut list).as_deref(), Some("item0"), "its question was taken back");
}

#[test]
fn an_item_answered_for_is_not_asked_about_again() {
    let mut list = undocumented(2);
    let (key, _) = list.take_question().expect("asked");
    list.document(key, None);

    assert_eq!(asks_about(&mut list), None, "answered, if with nothing");
}

#[test]
fn an_item_that_came_with_its_documentation_is_not_asked_about() {
    let documented =
        items(1).into_iter().map(|item| Item { documentation: Some("Doc.".into()), ..item });
    let mut list = CompletionPanel::new(bucket(0, documented.collect(), 0), 0, "");

    assert!(list.take_question().is_none());
    assert_eq!(list.documentation(), Some("Doc."));
}

#[test]
fn documentation_sent_on_request_shows_only_while_its_item_is_chosen() {
    let mut list = undocumented(2);
    let (key, _) = list.take_question().expect("asked");

    list.document(key, Some("Adds things up.".into()));
    assert_eq!(list.documentation(), Some("Adds things up."));
    list.step(1);

    assert_eq!(list.documentation(), None);
}

#[test]
fn documentation_outlives_the_list_being_refilled_for_the_same_name() {
    let mut list = undocumented(2);
    let (key, _) = list.take_question().expect("asked");
    list.document(key, Some("Adds things up.".into()));

    list.show(bucket(0, sent_on_request(2), 1), 0, "item");

    assert_eq!(list.documentation(), Some("Adds things up."));
    assert_eq!(asks_about(&mut list), None);
}

/// Two items, the first documented with `documentation`.
fn documented(documentation: &str) -> CompletionPanel {
    let mut list = undocumented(2);
    let (key, _) = list.take_question().expect("asked");
    list.document(key, Some(documentation.into()));
    list
}

/// Where a list documented with `documentation` goes, with no host, from `cursor`.
fn documented_at(full: Rect, (x, y): (u16, u16), documentation: &str) -> Layout {
    let cursor = Some(Position { x, y });
    documented(documentation).lay_out(full, cursor, None, None)
}

#[test]
fn documentation_goes_right_of_the_list_when_it_fits_there() {
    let placed = documented_at(full(), (10, 5), "Adds things up.");

    assert_eq!(
        placed.list.x,
        10 - PopupFrame::BORDER - PopupFrame::PADDING,
        "its text from the cursor's column"
    );
    let right = placed.list.right();
    assert_eq!(
        placed.documentation,
        Some(Rect::new(right, 6, DOC_MIN_WIDTH, 1 + PopupFrame::CHROME.height))
    );
}

#[test]
fn documentation_goes_left_of_the_list_when_the_right_has_no_room() {
    let placed = documented_at(full(), (100, 5), "Adds things up.");

    assert_eq!(
        placed.list.x,
        100 - PopupFrame::BORDER - PopupFrame::PADDING,
        "the list stays where it is"
    );
    let left = placed.list.x - DOC_MIN_WIDTH;
    assert_eq!(placed.documentation.map(|docs| docs.x), Some(left));
}

#[test]
fn documentation_is_left_out_with_no_room_on_either_side() {
    let list = documented("Adds things up.").width();
    let narrow = Rect { width: list + DOC_MIN_WIDTH - 1, ..full() };

    assert_eq!(documented_at(narrow, (0, 5), "Adds things up.").documentation, None);
}

#[test]
fn documentation_is_as_wide_as_its_longest_line_up_to_the_room_beside_the_list() {
    let line = "x".repeat(70);

    let list = documented(&line).width();
    let roomy = documented_at(full(), (0, 5), &line);
    let cramped = documented_at(Rect { width: list + 50, ..full() }, (0, 5), &line);

    assert_eq!(roomy.documentation.map(|docs| docs.width), Some(72));
    assert_eq!(cramped.documentation.map(|docs| docs.width), Some(50));
}

#[test]
fn documentation_is_taller_than_the_list_up_to_its_most_rows() {
    let lines: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
    let long = format!("```\n{}\n```", lines.join("\n"));

    let placed = documented_at(full(), (0, 5), &long);

    assert_eq!(placed.list.height, 2 + PopupFrame::CHROME.height);
    let shape = placed.documentation.map(|docs| (docs.y, docs.height));
    assert_eq!(shape, Some((6, DOC_MAX_ROWS + PopupFrame::CHROME.height)));
}

#[test]
fn documentation_over_the_line_grows_up_from_the_bottom_of_the_list() {
    let long = (0..20).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");

    let placed = documented_at(full(), (0, 37), &long);

    assert_eq!(placed.list.bottom(), 37, "turned over the line near the status line");
    assert_eq!(placed.documentation.map(|docs| docs.bottom()), Some(37));
}

fn bounds() -> Rect {
    Rect::new(0, 0, 120, 40)
}

#[test]
fn the_labels_start_under_the_name_inside_the_border_and_padding() {
    let x = 10 - PopupFrame::BORDER - PopupFrame::PADDING;
    let labels = labels_at(Some(Position::new(10, 3)), Some(Position::new(14, 3)), bounds());
    assert_eq!(labels, Some(Position::new(x, 3)));
}

#[test]
fn the_labels_go_below_the_row_the_name_wrapped_onto() {
    let x = 70 - PopupFrame::BORDER - PopupFrame::PADDING;
    let labels = labels_at(Some(Position::new(70, 3)), Some(Position::new(2, 4)), bounds());
    assert_eq!(labels, Some(Position::new(x, 4)));
}

#[test]
fn the_labels_follow_the_cursor_with_no_name_drawn() {
    let x = 14 - PopupFrame::BORDER - PopupFrame::PADDING;
    assert_eq!(labels_at(None, Some(Position::new(14, 3)), bounds()), Some(Position::new(x, 3)));
}

#[test]
fn a_name_at_the_left_edge_keeps_the_list_inside_the_window() {
    let bounds = Rect { x: 5, ..bounds() };
    let labels = labels_at(Some(Position::new(5, 3)), Some(Position::new(7, 3)), bounds);
    assert_eq!(labels, Some(Position::new(5, 3)));
}

#[test]
fn the_list_sits_under_the_line_being_typed_without_a_host() {
    let panel = panel_of(3);
    let cursor = Some(Position::new(8, 20));

    let x = 8 - PopupFrame::BORDER - PopupFrame::PADDING;
    assert_eq!(panel.lay_out(full(), cursor, None, None).list.as_position(), (x, 21).into());
}

#[test]
fn the_chosen_row_stays_in_view_when_the_list_is_cut_short() {
    let mut panel = panel_of(12);
    panel.step(9);

    let (rows, chosen) = panel.window(4);

    assert_eq!(rows.len(), 4);
    assert_eq!(rows[chosen].label, "item9");
}

/// After a `.`, what was offered for the word before it is about another name.
#[test]
fn offers_about_an_older_name_are_not_shown() {
    let mut panel = CompletionPanel::new(bucket(0, offers(0, &["config"]), 1), 4, "");

    panel.show(bucket(1, offers(1, &["count"]), 2), 11, "");

    assert_eq!(rows(&panel), ["count"]);
}

#[test]
fn a_weak_match_from_the_first_server_sorts_below_the_seconds_good_one() {
    let panel = both_offering(&["helpmean"], &["length"], "len");

    assert_eq!(rows(&panel), ["length", "helpmean"], "len is barely in helpmean");
}

/// As in Helix: the first server's matches stay together above the second's, so a list
/// does not interleave two servers' rankings.
#[test]
fn a_good_match_from_the_first_server_sorts_above_a_closer_one_from_the_second() {
    let panel = both_offering(&["filename"], &["len"], "len");

    assert_eq!(rows(&panel), ["filename", "len"]);
}

#[test]
fn matches_as_close_as_each_other_keep_the_configured_server_order() {
    let panel = both_offering(&["load", "lock"], &["log"], "lo");

    assert_eq!(rows(&panel), ["load", "lock", "log"]);
}

#[test]
fn an_empty_first_answer_mounts_nothing_and_a_later_one_with_rows_does() {
    let nothing = landing::<(), ()>(None, Some(()), bucket(0, Vec::new(), 1), 4, "le");
    assert!(nothing.is_none(), "an empty list would still take Enter and Tab");

    let later = landing::<(), ()>(None, Some(()), bucket(1, offers(1, &["left"]), 1), 4, "le");

    let Some(Landing::Mount((), list)) = later else { panic!("the second answer mounts") };
    assert_eq!(rows(&list), ["left"]);
}

#[test]
fn an_answer_for_a_list_already_up_refreshes_it_even_when_empty() {
    let refresh = landing::<(), ()>(Some(()), None, bucket(0, Vec::new(), 1), 4, "le");

    assert!(matches!(refresh, Some(Landing::Refresh((), _))));
}

#[test]
fn an_answer_that_may_not_open_a_list_mounts_nothing() {
    let answer = bucket(0, offers(0, &["left"]), 1);

    assert!(landing::<(), ()>(None, None, answer, 4, "le").is_none());
}

#[test]
fn the_selection_stays_on_its_item_when_another_servers_answer_lands() {
    let mut panel = CompletionPanel::new(bucket(1, offers(1, &["log", "lock"]), 1), 4, "lo");
    panel.step(1);

    panel.show(bucket(0, offers(0, &["load"]), 1), 4, "lo");

    assert_eq!(rows(&panel), ["load", "log", "lock"], "the first server's row goes first");
    let (chosen, _) = panel.chosen().expect("a row");
    assert_eq!((&chosen.server, chosen.label.as_str()), (&server(1), "lock"));
}

#[test]
fn the_selection_stays_on_its_row_among_rows_of_the_same_name() {
    let mut same_name = offers(1, &["new", "new"]);
    same_name[1].text = "new_in".into();
    let mut panel = CompletionPanel::new(bucket(1, same_name, 1), 0, "");
    panel.step(1);

    panel.show(bucket(0, offers(0, &["next"]), 1), 0, "");

    assert_eq!(panel.chosen().expect("a row").0.text, "new_in");
}

#[test]
fn the_chosen_item_is_measured_against_what_its_own_server_was_asked() {
    let mut panel = CompletionPanel::new(bucket(0, offers(0, &["load"]), 1), 4, "lo");
    panel.show(bucket(1, offers(1, &["log"]), 2), 4, "lo");

    let first = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 1 };
    assert_eq!(panel.chosen().expect("a row").1, first);
    panel.step(1);
    assert_eq!(panel.chosen().expect("a row").1, Origin { epoch: 2, ..first });
}
