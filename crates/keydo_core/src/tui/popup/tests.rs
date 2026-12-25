use super::*;

/// Where a popup goes: the main area, the cursor, and what to keep clear of.
struct Space {
    main: Rect,
    cursor: Option<Position>,
    avoid: Vec<Rect>,
}

/// A 100 by 40 window, nothing docked, with the cursor drawn at `cursor`.
fn space(cursor: Option<Position>) -> Space {
    Space { main: Rect::new(0, 0, 100, 40), cursor, avoid: Vec::new() }
}

fn beside_cursor(space: Space, width: u16, height: u16, side: Side) -> Rect {
    beside(space.main, space.avoid, space.cursor, Size { width, height }, side)
}

fn at(x: u16, y: u16) -> Option<Position> {
    Some(Position { x, y })
}

#[test]
fn a_top_right_popup_sits_in_the_corner_of_the_main_area() {
    let docked = Space { main: Rect::new(0, 1, 100, 38), ..space(None) };

    assert_eq!(top_right(docked.main, Size { width: 30, height: 5 }), Rect::new(70, 1, 30, 5));
}

#[test]
fn a_top_right_popup_shrinks_to_the_main_area() {
    let small = Space { main: Rect::new(2, 0, 20, 4), ..space(None) };

    assert_eq!(top_right(small.main, Size { width: 30, height: 9 }), Rect::new(2, 0, 20, 4));
}

#[test]
fn a_popup_sits_on_the_side_it_asks_for_from_the_anchors_column() {
    assert_eq!(beside_cursor(space(at(10, 20)), 30, 5, Side::Above), Rect::new(10, 15, 30, 5));
    assert_eq!(beside_cursor(space(at(10, 20)), 30, 5, Side::Below), Rect::new(10, 21, 30, 5));
}

#[test]
fn a_popup_without_room_goes_to_the_roomier_side() {
    assert_eq!(beside_cursor(space(at(0, 2)), 30, 5, Side::Above).y, 3, "too near the top");
    let near_bottom = beside_cursor(space(at(0, 37)), 30, 5, Side::Below);
    assert_eq!(near_bottom, Rect::new(0, 32, 30, 5), "too near the bottom");
}

#[test]
fn a_popup_too_tall_for_either_side_shrinks_to_the_roomier_one() {
    let area = beside_cursor(space(at(0, 10)), 30, 60, Side::Above);

    assert_eq!((area.y, area.height), (11, 29), "below has 29 rows, above 10");
}

#[test]
fn a_popup_near_the_right_edge_moves_left_to_fit() {
    assert_eq!(beside_cursor(space(at(90, 20)), 30, 5, Side::Below).x, 70);
}

#[test]
fn a_popup_with_no_anchor_takes_the_bottom_left() {
    assert_eq!(beside_cursor(space(None), 30, 5, Side::Above), Rect::new(0, 35, 30, 5));
}

#[test]
fn a_popup_keeps_out_of_the_docked_widgets() {
    let docked = Space { main: Rect::new(0, 0, 100, 39), ..space(at(0, 36)) };

    assert_eq!(beside_cursor(docked, 30, 5, Side::Below).y, 31, "above, clear of the last row");
}

#[test]
fn an_anchor_in_a_docked_widget_is_no_anchor() {
    let docked = Space { main: Rect::new(0, 0, 100, 39), ..space(at(10, 39)) };

    assert_eq!(beside_cursor(docked, 30, 5, Side::Above), Rect::new(0, 34, 30, 5));
}

#[test]
fn a_popup_keeps_clear_of_one_already_up_when_the_other_side_holds_it() {
    let space = Space { avoid: vec![Rect::new(0, 30, 70, 3)], ..space(at(0, 33)) };

    let completion = beside_cursor(space, 60, 12, Side::Below);

    assert_eq!(completion, Rect::new(0, 34, 60, 6), "below, shrunk, rather than over it");
}

#[test]
fn a_popup_with_nowhere_clear_to_go_takes_its_own_side() {
    let space = Space { avoid: vec![Rect::new(0, 2, 70, 3)], ..space(at(0, 1)) };

    assert_eq!(beside_cursor(space, 60, 12, Side::Below).y, 2, "one row above holds nothing");
}

#[test]
fn a_popup_stays_inside_a_window_that_does_not_start_at_the_origin() {
    let space = Space { main: Rect::new(10, 5, 50, 20), ..space(at(12, 6)) };

    let area = beside_cursor(space, 80, 5, Side::Above);

    assert_eq!(area, Rect::new(10, 7, 50, 5), "turned below, and no wider than the window");
}

#[test]
fn an_empty_popup_takes_no_room() {
    assert_eq!(beside_cursor(space(at(4, 9)), 30, 0, Side::Above).area(), 0);
}

#[test]
fn text_in_a_framed_popup_starts_in_the_column_it_is_placed_for() {
    let bounds = Rect::new(0, 0, 100, 40);

    assert_eq!(PopupFrame::origin_for_text_at(Position { x: 10, y: 3 }, bounds).x, 8);
    assert_eq!(PopupFrame::origin_for_text_at(Position { x: 1, y: 3 }, bounds).x, 0);
}

#[test]
fn scrolling_by_half_stops_at_either_end() {
    let mut scroll = Scroll::default();

    scroll.ask(ScrollDirection::Down);
    scroll.ask(ScrollDirection::Down);
    scroll.ask(ScrollDirection::Down);
    assert_eq!(scroll.top(10, 25), 15, "the last row at the bottom");
    scroll.settle(10, 25);
    scroll.ask(ScrollDirection::Up);
    assert_eq!(scroll.top(10, 25), 10);
}

fn panel<'a>(header: Option<&'a str>, markdown: &'a str) -> MarkdownPanel<'a> {
    let header = header.map_or(Header::Absent, |code| Header::Code { code, language: None });
    MarkdownPanel::new(header, markdown)
}

#[test]
fn nothing_to_show_is_empty() {
    assert!(panel(Some("  "), "\n").is_empty());
    assert!(!panel(None, "Text.").is_empty());
    assert!(!panel(Some("fn a()"), "").is_empty());
}

#[test]
fn a_panel_is_as_wide_as_its_longest_line_and_its_frame() {
    assert_eq!(panel(None, "one\n\nthree").wanted_width(), 5 + PopupFrame::CHROME.width);
}

#[test]
fn a_panel_is_as_tall_as_its_lines_and_its_frame_up_to_its_most() {
    let shown = panel(None, "one\n\ntwo\n\nthree");
    let chrome = PopupFrame::CHROME.height;

    assert_eq!(shown.height(20, 40), 5 + chrome);
    assert_eq!(shown.height(20, 2 + chrome), 1 + chrome, "ending on a blank line");
    assert_eq!(panel(None, "").height(20, 40), 0);
}

#[test]
fn a_panel_cut_short_by_the_room_still_ends_on_text() {
    let shown = panel(None, "one\n\ntwo\n\nthree");
    let space = Space { main: Rect::new(0, 0, 40, 6), ..space(at(2, 0)) };

    let area = shown.beside(
        space.main,
        space.avoid,
        space.cursor,
        Size { width: 40, height: 40 },
        Side::Below,
    );

    assert_eq!(area.height, 3 + PopupFrame::CHROME.height, "one, blank, two; not a blank last");
    assert_eq!(area.y, 1);
}

#[test]
fn a_panel_above_its_line_stays_against_it_when_cut_short() {
    let shown = panel(None, "one\n\ntwo\n\nthree");
    let space = Space { main: Rect::new(0, 0, 40, 7), ..space(at(2, 6)) };

    let area = shown.beside(
        space.main,
        space.avoid,
        space.cursor,
        Size { width: 40, height: 40 },
        Side::Above,
    );

    assert_eq!(area.bottom(), 6);
    assert_eq!(area.height, 3 + PopupFrame::CHROME.height);
}

#[test]
fn moves_asked_for_are_taken_in_turn_each_stopping_at_an_end() {
    let mut scroll = Scroll::default();
    scroll.ask(ScrollDirection::Down);
    scroll.settle(10, 25);

    // The first has nowhere to go; netted against the second, neither would move.
    scroll.ask(ScrollDirection::Up);
    scroll.ask(ScrollDirection::Up);
    scroll.ask(ScrollDirection::Down);

    assert_eq!(scroll.top(10, 25), 5);
    assert!(scroll.is_asked());
    scroll.settle(10, 25);
    assert!(!scroll.is_asked());
    assert_eq!(scroll.top(10, 25), 5);
}

#[test]
fn a_scroll_past_the_end_of_shorter_text_shows_its_last_rows() {
    let mut scroll = Scroll::default();
    scroll.ask(ScrollDirection::Down);
    scroll.ask(ScrollDirection::Down);
    scroll.settle(10, 25);

    assert_eq!(scroll.top(10, 12), 2);
}

fn drawn(panel: MarkdownPanel<'_>, width: u16, height: u16) -> Vec<String> {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    panel.render(area, &mut buf, &Theme::default(), &NoHighlight, None);
    (0..height).map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>()).collect()
}

#[test]
fn a_left_ruled_panel_has_a_rule_down_its_left_and_no_box() {
    let shown = panel(None, "**Goals**\n\n```\n⊢ p\n```").frame(PanelFrame::LeftRule);

    assert_eq!(
        drawn(shown.code_indent(0), 12, 4),
        ["│ Goals     ", "│           ", "│ ⊢ p       ", "│           ",]
    );
    assert_eq!(drawn(shown, 12, 4)[2], "│   ⊢ p     ", "set in as a popup sets it");
}

#[test]
fn a_left_ruled_panel_wraps_inside_its_padding() {
    let shown = panel(None, "one two three").frame(PanelFrame::LeftRule);

    assert_eq!(shown.wanted_width(), 13 + 3);
    assert_eq!(drawn(shown, 10, 2), ["│ one two ", "│ three   "]);
}

#[test]
fn a_header_takes_its_rows_and_its_rule() {
    assert_eq!(panel(Some("fn a()"), "Text.").header_rows(20), 2);
    assert_eq!(panel(None, "Text.").header_rows(20), 0);
}
