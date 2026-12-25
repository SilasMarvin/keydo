use super::*;
use crate::servers::status::Activity;

fn full() -> Rect {
    Rect { x: 0, y: 0, width: 120, height: 40 }
}

#[test]
fn a_panel_is_shown_only_when_a_server_is_loading_and_the_window_is_an_editor() {
    assert!(shows(true, 1), "an editor with a server loading");
    assert!(!shows(false, 1), "a picker, with the same server loading");
    assert!(!shows(true, 0), "an editor with nothing loading");
}

#[test]
fn nothing_loading_gives_the_panel_no_area() {
    let area = area_for(0, full());

    assert_eq!(area.height, 0);
    assert_eq!(area.width, 0);
}

#[test]
fn the_panel_sits_above_the_status_line_on_the_right() {
    let area = area_for(1, full());

    assert_eq!(area.height, BLOCK_HEIGHT, "one bordered block");
    assert_eq!(area.y + area.height, full().height, "at the bottom of the main area");
    assert_eq!(area.x + area.width, full().width, "flush right");
}

#[test]
fn a_second_server_makes_the_panel_taller_not_wider() {
    let one = area_for(1, full());
    let two = area_for(2, full());

    assert_eq!(two.height, one.height + BLOCK_HEIGHT);
    assert_eq!(two.width, one.width);
    assert_eq!(two.y + two.height, one.y + one.height, "both still clear the status line");
}

#[test]
fn the_panel_never_grows_into_the_status_line() {
    let cramped = Rect { x: 0, y: 0, width: 40, height: 6 };

    let area = area_for(8, cramped);

    assert!(area.y + area.height <= cramped.height);
}

#[test]
fn every_server_gets_its_own_block() {
    let areas = block_areas(area_for(3, full()), 3);

    assert_eq!(areas.len(), 3);
    for pair in areas.windows(2) {
        assert_eq!(pair[1].y, pair[0].y + BLOCK_HEIGHT, "stacked, not overlapping");
        assert_eq!(pair[1].width, pair[0].width);
    }
    assert!(areas.iter().all(|rect| rect.height == BLOCK_HEIGHT));
}

#[test]
fn a_block_that_does_not_fit_whole_is_left_out() {
    let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };

    let panel = area_for(4, cramped);
    let areas = block_areas(panel, 4);

    assert!(areas.len() < 4, "not all four fit in {} rows", panel.height);
    for rect in &areas {
        assert!(rect.y + rect.height <= panel.y + panel.height);
    }
}

#[test]
fn only_the_servers_that_are_still_getting_ready_are_listed() {
    let servers = vec![
        ("done".to_string(), State::Ready),
        ("broken".to_string(), State::Failed("no manifest".into())),
        ("waking".to_string(), State::Starting),
        (
            "working".to_string(),
            State::Loading {
                activity: Some(Activity { title: "Indexing".into(), percentage: Some(42) }),
            },
        ),
    ];

    let rows = rows_from(servers);

    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["waking", "working"], "ready and failed are not loading");
    assert_eq!(rows[0].percentage, None, "nothing reported yet");
    assert_eq!(rows[0].phase, "Starting");
    assert_eq!(rows[1].percentage, Some(42));
    assert_eq!(rows[1].phase, "Indexing");
}

/// Renders a bar the way the widget does.
fn bar(width: usize, percentage: Option<u32>, frame: usize) -> String {
    let mut cells = vec![TRACK; width];
    for span in fill(width, percentage, frame).spans() {
        for cell in &mut cells[span] {
            *cell = FILLED;
        }
    }
    cells.into_iter().collect()
}

#[test]
fn a_reported_percentage_fills_the_bar_from_the_left() {
    assert_eq!(bar(10, Some(0), 0), "░░░░░░░░░░");
    assert_eq!(bar(10, Some(50), 0), "█████░░░░░");
    assert_eq!(bar(10, Some(100), 0), "██████████");
}

#[test]
fn a_barely_started_stage_still_shows() {
    assert_eq!(bar(10, Some(1), 0), "█░░░░░░░░░");
}

#[test]
fn a_percentage_past_the_end_is_clamped_rather_than_overflowing() {
    assert_eq!(bar(10, Some(250), 0), "██████████");
}

#[test]
fn a_stage_with_no_percentage_moves_a_block_rightwards() {
    assert_eq!(bar(10, None, 0), "██░░░░░░░░");
    assert_eq!(bar(10, None, 1), "░██░░░░░░░");
    assert_eq!(bar(10, None, 2), "░░██░░░░░░");
}

#[test]
fn the_block_wraps_around_the_end_rather_than_reversing() {
    assert_eq!(bar(10, None, 8), "░░░░░░░░██");
    assert_eq!(bar(10, None, 9), "█░░░░░░░░█");
    assert_eq!(bar(10, None, 10), "██░░░░░░░░", "back to where it started, still rightwards");
}

#[test]
fn the_travelling_block_keeps_its_size_and_never_runs_past_the_end() {
    let width = 23;
    let cells = |frame| fill(width, None, frame).spans().map(|span| span.len()).sum::<usize>();
    let span = cells(0);
    assert!(span > 0 && span < width, "a block, not the whole bar and not nothing");

    for frame in 0..width * 3 {
        let filled = fill(width, None, frame);
        assert_eq!(cells(frame), span, "frame {frame} changed size");
        let spans: Vec<_> = filled.spans().collect();
        for range in &spans {
            assert!(range.end <= width, "frame {frame} ran past the end");
        }
        for pair in spans.windows(2) {
            assert!(pair[0].end <= pair[1].start, "frame {frame} overlaps: {spans:?}");
        }
    }
}

#[test]
fn a_bar_with_no_room_asks_for_nothing() {
    assert_eq!(fill(0, Some(50), 0), Fill::empty());
    assert_eq!(fill(0, None, 3), Fill::empty());
}

#[test]
fn a_frame_lasts_one_tick() {
    assert_eq!(frame_at(Duration::ZERO), 0);
    assert_eq!(frame_at(TICK), 1);
    assert_eq!(frame_at(TICK * 3), 3);
    assert_eq!(frame_at(TICK * 3 + TICK / 2), 3, "part of a tick is not another frame");
}

fn rendered(line: &Line<'_>) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

#[test]
fn the_label_puts_the_percentage_on_the_right() {
    let row = Row { name: "rust-analyzer".into(), phase: "Indexing".into(), percentage: Some(52) };
    let line = rendered(&label(&row, 30));
    assert_eq!(line, "Indexing                   52%");
    assert_eq!(line.chars().count(), 30);
}

#[test]
fn a_label_too_long_for_the_panel_is_trimmed_not_wrapped() {
    let row = Row {
        name: "rust-analyzer".into(),
        phase: "Building compile-time-deps for the workspace".into(),
        percentage: Some(7),
    };
    let line = rendered(&label(&row, 24));
    assert_eq!(line.chars().count(), 24, "one line, exactly the width");
    assert!(line.ends_with("7%"), "the number survives the trim: {line}");
    assert!(line.contains('…'), "and the text says it was trimmed: {line}");
}

#[test]
fn a_stage_with_no_percentage_leaves_the_right_empty() {
    let row = Row { name: "gopls".into(), phase: "Loading".into(), percentage: None };
    assert_eq!(rendered(&label(&row, 12)), "Loading     ");
}
