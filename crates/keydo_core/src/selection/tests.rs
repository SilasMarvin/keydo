use keydo_stdx::rope::RegexOptions;
use ropey::Rope;

use super::*;

#[test]
#[should_panic]
fn test_new_empty() {
    let _ = Selection::new(smallvec![], 0);
}

#[test]
fn test_create_normalizes_and_merges() {
    let sel = Selection::new(
        smallvec![
            Range::new(10, 12),
            Range::new(6, 7),
            Range::new(4, 5),
            Range::new(3, 4),
            Range::new(0, 6),
            Range::new(7, 8),
            Range::new(9, 13),
            Range::new(13, 14),
        ],
        0,
    );

    let res = sel
        .ranges
        .into_iter()
        .map(|range| format!("{}/{}", range.anchor, range.head))
        .collect::<Vec<String>>()
        .join(",");

    assert_eq!(res, "0/6,6/7,7/8,9/13,13/14");

    // it correctly calculates a new primary index
    let sel = Selection::new(smallvec![Range::new(0, 2), Range::new(1, 5), Range::new(4, 7)], 2);

    let res = sel
        .ranges
        .into_iter()
        .map(|range| format!("{}/{}", range.anchor, range.head))
        .collect::<Vec<String>>()
        .join(",");

    assert_eq!(res, "0/7");
    assert_eq!(sel.primary_index, 0);
}

#[test]
fn test_create_merges_adjacent_points() {
    let sel = Selection::new(
        smallvec![
            Range::new(10, 12),
            Range::new(12, 12),
            Range::new(12, 12),
            Range::new(10, 10),
            Range::new(8, 10),
        ],
        0,
    );

    let res = sel
        .ranges
        .into_iter()
        .map(|range| format!("{}/{}", range.anchor, range.head))
        .collect::<Vec<String>>()
        .join(",");

    assert_eq!(res, "8/10,10/12,12/12");
}

#[test]
fn test_contains() {
    let range = Range::new(10, 12);

    assert!(!range.contains(9));
    assert!(range.contains(10));
    assert!(range.contains(11));
    assert!(!range.contains(12));
    assert!(!range.contains(13));

    let range = Range::new(9, 6);
    assert!(!range.contains(9));
    assert!(range.contains(7));
    assert!(range.contains(6));

    let range = Range::new(9, 9);
    assert!(range.contains(9));
}

#[test]
fn test_overlaps() {
    fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
        Range::new(a.0, a.1).overlaps(&Range::new(b.0, b.1))
    }

    // Two non-zero-width ranges, no overlap.
    assert!(!overlaps((0, 3), (3, 6)));
    assert!(!overlaps((0, 3), (6, 3)));
    assert!(!overlaps((3, 0), (3, 6)));
    assert!(!overlaps((3, 0), (6, 3)));
    assert!(!overlaps((3, 6), (0, 3)));
    assert!(!overlaps((3, 6), (3, 0)));
    assert!(!overlaps((6, 3), (0, 3)));
    assert!(!overlaps((6, 3), (3, 0)));

    // Two non-zero-width ranges, overlap.
    assert!(overlaps((0, 4), (3, 6)));
    assert!(overlaps((0, 4), (6, 3)));
    assert!(overlaps((4, 0), (3, 6)));
    assert!(overlaps((4, 0), (6, 3)));
    assert!(overlaps((3, 6), (0, 4)));
    assert!(overlaps((3, 6), (4, 0)));
    assert!(overlaps((6, 3), (0, 4)));
    assert!(overlaps((6, 3), (4, 0)));

    // Zero-width and non-zero-width range, no overlap.
    assert!(!overlaps((0, 3), (3, 3)));
    assert!(!overlaps((3, 0), (3, 3)));
    assert!(!overlaps((3, 3), (0, 3)));
    assert!(!overlaps((3, 3), (3, 0)));

    // Zero-width and non-zero-width range, overlap.
    assert!(overlaps((1, 4), (1, 1)));
    assert!(overlaps((4, 1), (1, 1)));
    assert!(overlaps((1, 1), (1, 4)));
    assert!(overlaps((1, 1), (4, 1)));

    assert!(overlaps((1, 4), (3, 3)));
    assert!(overlaps((4, 1), (3, 3)));
    assert!(overlaps((3, 3), (1, 4)));
    assert!(overlaps((3, 3), (4, 1)));

    // Two zero-width ranges, no overlap.
    assert!(!overlaps((0, 0), (1, 1)));
    assert!(!overlaps((1, 1), (0, 0)));

    // Two zero-width ranges, overlap.
    assert!(overlaps((1, 1), (1, 1)));
}

#[test]
fn test_grapheme_aligned() {
    let r = Rope::from_str("\r\nHi\r\n");
    let s = r.slice(..);

    // Zero-width.
    assert_eq!(Range::new(0, 0).grapheme_aligned(s), Range::new(0, 0));
    assert_eq!(Range::new(1, 1).grapheme_aligned(s), Range::new(0, 0));
    assert_eq!(Range::new(2, 2).grapheme_aligned(s), Range::new(2, 2));
    assert_eq!(Range::new(3, 3).grapheme_aligned(s), Range::new(3, 3));
    assert_eq!(Range::new(4, 4).grapheme_aligned(s), Range::new(4, 4));
    assert_eq!(Range::new(5, 5).grapheme_aligned(s), Range::new(4, 4));
    assert_eq!(Range::new(6, 6).grapheme_aligned(s), Range::new(6, 6));

    // Forward.
    assert_eq!(Range::new(0, 1).grapheme_aligned(s), Range::new(0, 2));
    assert_eq!(Range::new(1, 2).grapheme_aligned(s), Range::new(0, 2));
    assert_eq!(Range::new(2, 3).grapheme_aligned(s), Range::new(2, 3));
    assert_eq!(Range::new(3, 4).grapheme_aligned(s), Range::new(3, 4));
    assert_eq!(Range::new(4, 5).grapheme_aligned(s), Range::new(4, 6));
    assert_eq!(Range::new(5, 6).grapheme_aligned(s), Range::new(4, 6));

    assert_eq!(Range::new(0, 2).grapheme_aligned(s), Range::new(0, 2));
    assert_eq!(Range::new(1, 3).grapheme_aligned(s), Range::new(0, 3));
    assert_eq!(Range::new(2, 4).grapheme_aligned(s), Range::new(2, 4));
    assert_eq!(Range::new(3, 5).grapheme_aligned(s), Range::new(3, 6));
    assert_eq!(Range::new(4, 6).grapheme_aligned(s), Range::new(4, 6));

    // Reverse.
    assert_eq!(Range::new(1, 0).grapheme_aligned(s), Range::new(2, 0));
    assert_eq!(Range::new(2, 1).grapheme_aligned(s), Range::new(2, 0));
    assert_eq!(Range::new(3, 2).grapheme_aligned(s), Range::new(3, 2));
    assert_eq!(Range::new(4, 3).grapheme_aligned(s), Range::new(4, 3));
    assert_eq!(Range::new(5, 4).grapheme_aligned(s), Range::new(6, 4));
    assert_eq!(Range::new(6, 5).grapheme_aligned(s), Range::new(6, 4));

    assert_eq!(Range::new(2, 0).grapheme_aligned(s), Range::new(2, 0));
    assert_eq!(Range::new(3, 1).grapheme_aligned(s), Range::new(3, 0));
    assert_eq!(Range::new(4, 2).grapheme_aligned(s), Range::new(4, 2));
    assert_eq!(Range::new(5, 3).grapheme_aligned(s), Range::new(6, 3));
    assert_eq!(Range::new(6, 4).grapheme_aligned(s), Range::new(6, 4));
}

#[test]
fn test_select_on_matches() {
    let r = Rope::from_str("Nobody expects the Spanish inquisition");
    let s = r.slice(..);

    let selection = Selection::single(0, r.len_chars());
    assert_eq!(
        select_on_matches(s, &selection, &RopeRegex::new(r"[A-Z][a-z]*").unwrap()),
        Some(Selection::new(smallvec![Range::new(0, 6), Range::new(19, 26)], 0))
    );

    let r = Rope::from_str("This\nString\n\ncontains multiple\nlines");
    let s = r.slice(..);

    let start_of_line =
        RopeRegex::with_options(r"^", RegexOptions::default().with_multi_line(true)).unwrap();
    let end_of_line =
        RopeRegex::with_options(r"$", RegexOptions::default().with_multi_line(true)).unwrap();

    // line without ending
    assert_eq!(
        select_on_matches(s, &Selection::single(0, 4), &start_of_line),
        Some(Selection::single(0, 0))
    );
    assert_eq!(select_on_matches(s, &Selection::single(0, 4), &end_of_line), None);
    // line with ending
    assert_eq!(
        select_on_matches(s, &Selection::single(0, 5), &start_of_line),
        Some(Selection::single(0, 0))
    );
    assert_eq!(
        select_on_matches(s, &Selection::single(0, 5), &end_of_line),
        Some(Selection::single(4, 4))
    );
    // line with start of next line
    assert_eq!(
        select_on_matches(s, &Selection::single(0, 6), &start_of_line),
        Some(Selection::new(smallvec![Range::point(0), Range::point(5)], 0))
    );
    assert_eq!(
        select_on_matches(s, &Selection::single(0, 6), &end_of_line),
        Some(Selection::single(4, 4))
    );

    // multiple lines
    assert_eq!(
        select_on_matches(
            s,
            &Selection::single(0, s.len_chars()),
            &RopeRegex::with_options(r"^[a-z ]*$", RegexOptions::default().with_multi_line(true))
                .unwrap()
        ),
        Some(Selection::new(
            smallvec![Range::point(12), Range::new(13, 30), Range::new(31, 36)],
            0
        ))
    );
}

#[test]
fn test_line_range() {
    let r = Rope::from_str("\r\nHi\r\nthere!");
    let s = r.slice(..);

    // Zero-width ranges.
    assert_eq!(Range::new(0, 0).line_range(s), (0, 0));
    assert_eq!(Range::new(1, 1).line_range(s), (0, 0));
    assert_eq!(Range::new(2, 2).line_range(s), (1, 1));
    assert_eq!(Range::new(3, 3).line_range(s), (1, 1));

    // Forward ranges.
    assert_eq!(Range::new(0, 1).line_range(s), (0, 0));
    assert_eq!(Range::new(0, 2).line_range(s), (0, 0));
    assert_eq!(Range::new(0, 3).line_range(s), (0, 1));
    assert_eq!(Range::new(1, 2).line_range(s), (0, 0));
    assert_eq!(Range::new(2, 3).line_range(s), (1, 1));
    assert_eq!(Range::new(3, 8).line_range(s), (1, 2));
    assert_eq!(Range::new(0, 12).line_range(s), (0, 2));

    // Reverse ranges.
    assert_eq!(Range::new(1, 0).line_range(s), (0, 0));
    assert_eq!(Range::new(2, 0).line_range(s), (0, 0));
    assert_eq!(Range::new(3, 0).line_range(s), (0, 1));
    assert_eq!(Range::new(2, 1).line_range(s), (0, 0));
    assert_eq!(Range::new(3, 2).line_range(s), (1, 1));
    assert_eq!(Range::new(8, 3).line_range(s), (1, 2));
    assert_eq!(Range::new(12, 0).line_range(s), (0, 2));
}

#[test]
fn selection_line_ranges() {
    let (text, selection) = crate::test::print(
        r#"                                           L0
            #[|these]# line #(|ranges)# are #(|merged)#   L1
                                                          L2
            single one-line #(|range)#                    L3
                                                          L4
            single #(|multiline                           L5
            range)#                                       L6
                                                          L7
            these #(|multiline                            L8
            ranges)# are #(|also                          L9
            merged)#                                      L10
                                                          L11
            adjacent #(|ranges)#                          L12
            are merged #(|the same way)#                  L13
            "#,
    );
    let rope = Rope::from_str(&text);
    assert_eq!(
        vec![(1, 1), (3, 3), (5, 6), (8, 10), (12, 13)],
        selection.line_ranges(rope.slice(..)).collect::<Vec<_>>(),
    );
}

#[test]
fn test_cursor() {
    let r = Rope::from_str("\r\nHi\r\nthere!");
    let s = r.slice(..);

    // Zero-width ranges.
    assert_eq!(Range::new(0, 0).cursor(s), 0);
    assert_eq!(Range::new(2, 2).cursor(s), 2);
    assert_eq!(Range::new(3, 3).cursor(s), 3);

    // Forward ranges.
    assert_eq!(Range::new(0, 2).cursor(s), 0);
    assert_eq!(Range::new(0, 3).cursor(s), 2);
    assert_eq!(Range::new(3, 6).cursor(s), 4);

    // Reverse ranges.
    assert_eq!(Range::new(2, 0).cursor(s), 0);
    assert_eq!(Range::new(6, 2).cursor(s), 2);
    assert_eq!(Range::new(6, 3).cursor(s), 3);
}

#[test]
fn test_put_cursor() {
    let r = Rope::from_str("\r\nHi\r\nthere!");
    let s = r.slice(..);

    // Zero-width ranges.
    assert_eq!(Range::new(0, 0).put_cursor(s, 0, true), Range::new(0, 2));
    assert_eq!(Range::new(0, 0).put_cursor(s, 2, true), Range::new(0, 3));
    assert_eq!(Range::new(2, 3).put_cursor(s, 4, true), Range::new(2, 6));
    assert_eq!(Range::new(2, 8).put_cursor(s, 4, true), Range::new(2, 6));
    assert_eq!(Range::new(8, 8).put_cursor(s, 4, true), Range::new(9, 4));

    // Forward ranges.
    assert_eq!(Range::new(3, 6).put_cursor(s, 0, true), Range::new(4, 0));
    assert_eq!(Range::new(3, 6).put_cursor(s, 2, true), Range::new(4, 2));
    assert_eq!(Range::new(3, 6).put_cursor(s, 3, true), Range::new(3, 4));
    assert_eq!(Range::new(3, 6).put_cursor(s, 4, true), Range::new(3, 6));
    assert_eq!(Range::new(3, 6).put_cursor(s, 6, true), Range::new(3, 7));
    assert_eq!(Range::new(3, 6).put_cursor(s, 8, true), Range::new(3, 9));

    // Reverse ranges.
    assert_eq!(Range::new(6, 3).put_cursor(s, 0, true), Range::new(6, 0));
    assert_eq!(Range::new(6, 3).put_cursor(s, 2, true), Range::new(6, 2));
    assert_eq!(Range::new(6, 3).put_cursor(s, 3, true), Range::new(6, 3));
    assert_eq!(Range::new(6, 3).put_cursor(s, 4, true), Range::new(6, 4));
    assert_eq!(Range::new(6, 3).put_cursor(s, 6, true), Range::new(4, 7));
    assert_eq!(Range::new(6, 3).put_cursor(s, 8, true), Range::new(4, 9));
}

#[test]
fn test_clamp_to() {
    let sel = Selection::new(smallvec![Range::new(0, 5), Range::new(8, 12), Range::new(20, 25)], 1);
    let clamped = sel.clamp_to(10);
    assert_eq!(clamped.ranges()[0], Range::new(0, 5));
    assert_eq!(clamped.ranges()[1], Range::new(8, 10));
    assert_eq!(clamped.ranges()[2], Range::new(10, 10));
    // Primary index is preserved.
    assert_eq!(clamped.primary_index(), 1);
}

#[test]
fn test_clamp_to_no_op_when_in_bounds() {
    let sel = Selection::point(3).clamp_to(100);
    assert_eq!(sel, Selection::point(3));
}

#[test]
fn test_clamp_to_zero() {
    let sel = Selection::new(smallvec![Range::new(0, 5)], 0).clamp_to(0);
    assert_eq!(sel.ranges()[0], Range::new(0, 0));
}

#[test]
fn test_ensure_invariants_preserves_zero_width_cursor() {
    // Regression: `ensure_invariants` used to call `min_width_1` and
    // widen zero-width cursors into 1-grapheme selections. The
    // `Range` contract explicitly allows zero-width ranges (anchor
    // and head "can be in any order, or even share the same
    // position"), so `ensure_invariants` must preserve them.
    let rope = Rope::from_str("hello");
    let slice = rope.slice(..);
    let sel = Selection::point(2).ensure_invariants(slice);
    assert_eq!(sel.ranges()[0], Range::point(2));
}

#[test]
fn test_min_width_1_widens_only_bare_cursors() {
    let rope = Rope::from_str("hello");
    let slice = rope.slice(..);

    assert_eq!(Range::point(2).min_width_1(slice), Range::new(2, 3));
    assert_eq!(Range::new(1, 4).min_width_1(slice), Range::new(1, 4));
    assert_eq!(Range::new(4, 1).min_width_1(slice), Range::new(4, 1));
    assert_eq!(Range::point(5).min_width_1(slice), Range::point(5));
}

#[test]
fn test_min_width_1_widens_by_grapheme_not_char() {
    // "a", then the three code points of a ZWJ emoji cluster, then "b".
    let rope = Rope::from_str("a\u{1f469}\u{200d}\u{1f4bb}b");
    let slice = rope.slice(..);

    assert_eq!(
        Range::point(1).min_width_1(slice),
        Range::new(1, 4),
        "the whole cluster is covered, not its first code point"
    );
}

#[test]
fn test_min_width_1_keeps_adjacent_cursors_apart() {
    // Ranges are exclusive on the right, so `[3,4)` and `[4,5)` share an edge
    // without overlapping, and `normalize` leaves them apart.
    let rope = Rope::from_str("hello world");
    let slice = rope.slice(..);
    let selection =
        Selection::point(3).push(Range::point(4)).push(Range::point(10)).min_width_1(slice);

    assert_eq!(
        selection.ranges(),
        &[Range::new(3, 4), Range::new(4, 5), Range::new(10, 11)],
        "every cursor survives widening as its own range"
    );
}

#[test]
fn test_min_width_1_is_idempotent() {
    let rope = Rope::from_str("hello");
    let slice = rope.slice(..);
    let once = Selection::point(0).push(Range::point(5)).min_width_1(slice);

    assert_eq!(once.clone().min_width_1(slice), once);
}

#[test]
fn test_split_on_matches() {
    let text = Rope::from(" abcd efg wrs   xyz 123 456");

    let selection = Selection::new(smallvec![Range::new(0, 9), Range::new(11, 20),], 0);

    let result = split_on_matches(text.slice(..), &selection, &RopeRegex::new(r"\s+").unwrap());

    assert_eq!(
        result.ranges(),
        &[
            // A leading match leaves an empty range so a full match still has a selection.
            Range::new(0, 0),
            Range::new(1, 5),
            Range::new(6, 9),
            Range::new(11, 13),
            Range::new(16, 19),
            // In contrast to the comment above, there is no
            // _trailing_ zero-width range despite the trailing
            // match, because ranges are exclusive on the right.
        ]
    );

    assert_eq!(
        result.iter().map(|range| range.fragment(text.slice(..))).collect::<Vec<_>>(),
        &["", "abcd", "efg", "rs", "xyz"]
    );
}

#[test]
fn test_trim_selections() {
    let text = Rope::from("  hello  world  ");
    let slice = text.slice(..);

    // Surrounding whitespace is trimmed; internal whitespace is kept.
    let selection = Selection::single(0, 16);
    let result = trim_selections(slice, &selection).unwrap();
    assert_eq!(result.ranges(), &[Range::new(2, 14)]);

    // Range direction is preserved.
    let selection = Selection::single(16, 0);
    let result = trim_selections(slice, &selection).unwrap();
    assert_eq!(result.ranges(), &[Range::new(14, 2)]);

    // Empty and all-whitespace ranges are dropped; dropping every range
    // yields None.
    assert!(trim_selections(slice, &Selection::single(0, 2)).is_none());
    assert!(trim_selections(slice, &Selection::point(4)).is_none());

    // Whitespace-only ranges are dropped from multi-range selections and
    // the primary follows an overlapping survivor.
    let selection =
        Selection::new(smallvec![Range::new(0, 7), Range::new(7, 9), Range::new(9, 16)], 2);
    let result = trim_selections(slice, &selection).unwrap();
    assert_eq!(result.ranges(), &[Range::new(2, 7), Range::new(9, 14)]);
    assert_eq!(result.primary_index(), 1);
}

#[test]
fn test_merge_consecutive_ranges() {
    let selection = Selection::new(
        smallvec![
            Range::new(0, 1),
            Range::new(1, 10),
            Range::new(15, 20),
            Range::new(25, 26),
            Range::new(26, 30)
        ],
        4,
    );

    let result = selection.merge_consecutive_ranges();

    assert_eq!(result.ranges(), &[Range::new(0, 10), Range::new(15, 20), Range::new(25, 30)]);
    assert_eq!(result.primary_index, 2);

    let selection = Selection::new(smallvec![Range::new(0, 1)], 0);
    let result = selection.merge_consecutive_ranges();

    assert_eq!(result.ranges(), &[Range::new(0, 1)]);
    assert_eq!(result.primary_index, 0);

    let selection = Selection::new(
        smallvec![
            Range::new(0, 1),
            Range::new(1, 5),
            Range::new(5, 8),
            Range::new(8, 10),
            Range::new(10, 15),
            Range::new(18, 25)
        ],
        3,
    );

    let result = selection.merge_consecutive_ranges();

    assert_eq!(result.ranges(), &[Range::new(0, 15), Range::new(18, 25)]);
    assert_eq!(result.primary_index, 0);
}

#[test]
fn test_selection_contains() {
    fn contains(a: Vec<(usize, usize)>, b: Vec<(usize, usize)>) -> bool {
        let sela = Selection::new(a.iter().map(|a| Range::new(a.0, a.1)).collect(), 0);
        let selb = Selection::new(b.iter().map(|b| Range::new(b.0, b.1)).collect(), 0);
        sela.contains(&selb)
    }

    // exact match
    assert!(contains(vec!((1, 1)), vec!((1, 1))));

    // larger set contains smaller
    assert!(contains(vec!((1, 1), (2, 2), (3, 3)), vec!((2, 2))));

    // multiple matches
    assert!(contains(vec!((1, 1), (2, 2)), vec!((1, 1), (2, 2))));

    // smaller set can't contain bigger
    assert!(!contains(vec!((1, 1)), vec!((1, 1), (2, 2))));

    assert!(contains(vec!((1, 1), (2, 4), (5, 6), (7, 9), (10, 13)), vec!((3, 4), (7, 9))));
    assert!(!contains(vec!((1, 1), (5, 6)), vec!((1, 6))));

    // multiple ranges of other are all contained in some ranges of self,
    assert!(contains(vec!((1, 4), (7, 10)), vec!((1, 2), (3, 4), (7, 9))));
}
