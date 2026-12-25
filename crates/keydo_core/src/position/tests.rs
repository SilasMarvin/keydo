use ropey::Rope;

use super::*;
use crate::tui::widget::document::text_annotation::InlineAnnotation;

#[test]
fn test_ordering() {
    // (0, 5) is less than (1, 0)
    assert!(Position::new(0, 5) < Position::new(1, 0));
}

#[test]
fn test_coords_at_pos() {
    let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ");
    let slice = text.slice(..);
    assert_eq!(coords_at_pos(slice, 0), (0, 0).into());
    assert_eq!(coords_at_pos(slice, 5), (0, 5).into()); // position on \n
    assert_eq!(coords_at_pos(slice, 6), (1, 0).into()); // position on w
    assert_eq!(coords_at_pos(slice, 7), (1, 1).into()); // position on o
    assert_eq!(coords_at_pos(slice, 10), (1, 4).into()); // position on d

    // Test with wide characters.
    let text = Rope::from("今日はいい\n");
    let slice = text.slice(..);
    assert_eq!(coords_at_pos(slice, 0), (0, 0).into());
    assert_eq!(coords_at_pos(slice, 1), (0, 1).into());
    assert_eq!(coords_at_pos(slice, 2), (0, 2).into());
    assert_eq!(coords_at_pos(slice, 3), (0, 3).into());
    assert_eq!(coords_at_pos(slice, 4), (0, 4).into());
    assert_eq!(coords_at_pos(slice, 5), (0, 5).into());
    assert_eq!(coords_at_pos(slice, 6), (1, 0).into());

    // Test with grapheme clusters.
    let text = Rope::from("a̐éö̲\r\n");
    let slice = text.slice(..);
    assert_eq!(coords_at_pos(slice, 0), (0, 0).into());
    assert_eq!(coords_at_pos(slice, 2), (0, 1).into());
    assert_eq!(coords_at_pos(slice, 4), (0, 2).into());
    assert_eq!(coords_at_pos(slice, 7), (0, 3).into());
    assert_eq!(coords_at_pos(slice, 9), (1, 0).into());

    // Test with wide-character grapheme clusters.
    let text = Rope::from("किमपि\n");
    let slice = text.slice(..);
    assert_eq!(coords_at_pos(slice, 0), (0, 0).into());
    assert_eq!(coords_at_pos(slice, 2), (0, 1).into());
    assert_eq!(coords_at_pos(slice, 3), (0, 2).into());
    assert_eq!(coords_at_pos(slice, 5), (0, 3).into());
    assert_eq!(coords_at_pos(slice, 6), (1, 0).into());

    // Test with tabs.
    let text = Rope::from("\tHello\n");
    let slice = text.slice(..);
    assert_eq!(coords_at_pos(slice, 0), (0, 0).into());
    assert_eq!(coords_at_pos(slice, 1), (0, 1).into());
    assert_eq!(coords_at_pos(slice, 2), (0, 2).into());
}

#[test]
fn test_visual_off_from_block() {
    let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ");
    let slice = text.slice(..);
    let annot = TextAnnotations::default();
    let text_fmt = TextFormat::default();
    assert_eq!(visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0, (0, 0).into());
    assert_eq!(visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0, (0, 5).into()); // position on \n
    assert_eq!(visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0, (1, 0).into()); // position on w
    assert_eq!(visual_offset_from_block(slice, 0, 7, &text_fmt, &annot).0, (1, 1).into()); // position on o
    assert_eq!(visual_offset_from_block(slice, 0, 10, &text_fmt, &annot).0, (1, 4).into()); // position on d

    // Test with wide characters.
    let text = Rope::from("今日はいい\n");
    let slice = text.slice(..);
    assert_eq!(visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0, (0, 0).into());
    assert_eq!(visual_offset_from_block(slice, 0, 1, &text_fmt, &annot).0, (0, 2).into());
    assert_eq!(visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0, (0, 4).into());
    assert_eq!(visual_offset_from_block(slice, 0, 3, &text_fmt, &annot).0, (0, 6).into());
    assert_eq!(visual_offset_from_block(slice, 0, 4, &text_fmt, &annot).0, (0, 8).into());
    assert_eq!(visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0, (0, 10).into());
    assert_eq!(visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0, (1, 0).into());

    // Test with grapheme clusters.
    let text = Rope::from("a̐éö̲\r\n");
    let slice = text.slice(..);
    assert_eq!(visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0, (0, 0).into());
    assert_eq!(visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0, (0, 1).into());
    assert_eq!(visual_offset_from_block(slice, 0, 4, &text_fmt, &annot).0, (0, 2).into());
    assert_eq!(visual_offset_from_block(slice, 0, 7, &text_fmt, &annot).0, (0, 3).into());
    assert_eq!(visual_offset_from_block(slice, 0, 9, &text_fmt, &annot).0, (1, 0).into());

    // Test with wide-character grapheme clusters.
    let text = Rope::from("किमपि\n");
    let slice = text.slice(..);
    assert_eq!(visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0, (0, 0).into());
    assert_eq!(visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0, (0, 2).into());
    assert_eq!(visual_offset_from_block(slice, 0, 3, &text_fmt, &annot).0, (0, 3).into());
    assert_eq!(visual_offset_from_block(slice, 0, 5, &text_fmt, &annot).0, (0, 5).into());
    assert_eq!(visual_offset_from_block(slice, 0, 6, &text_fmt, &annot).0, (1, 0).into());

    // Test with tabs.
    let text = Rope::from("\tHello\n");
    let slice = text.slice(..);
    assert_eq!(visual_offset_from_block(slice, 0, 0, &text_fmt, &annot).0, (0, 0).into());
    assert_eq!(visual_offset_from_block(slice, 0, 1, &text_fmt, &annot).0, (0, 4).into());
    assert_eq!(visual_offset_from_block(slice, 0, 2, &text_fmt, &annot).0, (0, 5).into());
}
#[test]
fn test_pos_at_coords() {
    let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ");
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (0, 0).into(), false), 0);
    assert_eq!(pos_at_coords(slice, (0, 5).into(), false), 5); // position on \n
    assert_eq!(pos_at_coords(slice, (0, 6).into(), false), 6); // position after \n
    assert_eq!(pos_at_coords(slice, (0, 6).into(), true), 5); // position after \n
    assert_eq!(pos_at_coords(slice, (1, 0).into(), false), 6); // position on w
    assert_eq!(pos_at_coords(slice, (1, 1).into(), false), 7); // position on o
    assert_eq!(pos_at_coords(slice, (1, 4).into(), false), 10); // position on d

    // Test with wide characters.
    let text = Rope::from("今日はいい\n");
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (0, 0).into(), false), 0);
    assert_eq!(pos_at_coords(slice, (0, 1).into(), false), 1);
    assert_eq!(pos_at_coords(slice, (0, 2).into(), false), 2);
    assert_eq!(pos_at_coords(slice, (0, 3).into(), false), 3);
    assert_eq!(pos_at_coords(slice, (0, 4).into(), false), 4);
    assert_eq!(pos_at_coords(slice, (0, 5).into(), false), 5);
    assert_eq!(pos_at_coords(slice, (0, 6).into(), false), 6);
    assert_eq!(pos_at_coords(slice, (0, 6).into(), true), 5);
    assert_eq!(pos_at_coords(slice, (1, 0).into(), false), 6);

    // Test with grapheme clusters.
    let text = Rope::from("a̐éö̲\r\n");
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (0, 0).into(), false), 0);
    assert_eq!(pos_at_coords(slice, (0, 1).into(), false), 2);
    assert_eq!(pos_at_coords(slice, (0, 2).into(), false), 4);
    assert_eq!(pos_at_coords(slice, (0, 3).into(), false), 7); // \r\n is one char here
    assert_eq!(pos_at_coords(slice, (0, 4).into(), false), 9);
    assert_eq!(pos_at_coords(slice, (0, 4).into(), true), 7);
    assert_eq!(pos_at_coords(slice, (1, 0).into(), false), 9);

    // Test with wide-character grapheme clusters.
    let text = Rope::from("किमपि");
    // 2 - 1 - 2 codepoints
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (0, 0).into(), false), 0);
    assert_eq!(pos_at_coords(slice, (0, 1).into(), false), 2);
    assert_eq!(pos_at_coords(slice, (0, 2).into(), false), 3);
    assert_eq!(pos_at_coords(slice, (0, 3).into(), false), 5);
    assert_eq!(pos_at_coords(slice, (0, 3).into(), true), 5);

    // Logical coordinates count a tab as one grapheme.
    let text = Rope::from("\tHello\n");
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (0, 0).into(), false), 0);
    assert_eq!(pos_at_coords(slice, (0, 1).into(), false), 1);
    assert_eq!(pos_at_coords(slice, (0, 2).into(), false), 2);

    // Test out of bounds.
    let text = Rope::new();
    let slice = text.slice(..);
    assert_eq!(pos_at_coords(slice, (10, 0).into(), true), 0);
    assert_eq!(pos_at_coords(slice, (0, 10).into(), true), 0);
    assert_eq!(pos_at_coords(slice, (10, 10).into(), true), 0);
}

#[test]
fn test_char_idx_at_visual_row_offset_inline_annotation() {
    let text = Rope::from("foo\nbar");
    let slice = text.slice(..);
    let mut text_fmt = TextFormat::default();
    let annotations = [InlineAnnotation::new(3, "x".repeat(100))];
    text_fmt.soft_wrap = true;

    assert_eq!(
        char_idx_at_visual_offset(
            slice,
            0,
            1,
            0,
            &text_fmt,
            TextAnnotations::default().add_inline_annotations(&annotations)
        ),
        (2, 1)
    );
}

#[test]
fn test_char_idx_at_visual_row_offset() {
    let text = Rope::from("ḧëḷḷö\nẅöṛḷḋ\nfoo");
    let slice = text.slice(..);
    let mut text_fmt = TextFormat::default();
    for i in 0isize..3isize {
        for j in -2isize..=2isize {
            if !(0..3).contains(&(i + j)) {
                continue;
            }
            println!("{i} {j}");
            assert_eq!(
                char_idx_at_visual_offset(
                    slice,
                    slice.line_to_char(i as usize),
                    j,
                    3,
                    &text_fmt,
                    &TextAnnotations::default(),
                )
                .0,
                slice.line_to_char((i + j) as usize) + 3
            );
        }
    }

    text_fmt.soft_wrap = true;
    let mut softwrapped_text = "foo ".repeat(10);
    softwrapped_text.push('\n');
    let last_char = softwrapped_text.len() - 1;

    let text = Rope::from(softwrapped_text.repeat(3));
    let slice = text.slice(..);
    assert_eq!(
        char_idx_at_visual_offset(slice, last_char, 0, 0, &text_fmt, &TextAnnotations::default(),)
            .0,
        32
    );
    assert_eq!(
        char_idx_at_visual_offset(slice, last_char, -1, 0, &text_fmt, &TextAnnotations::default(),)
            .0,
        16
    );
    assert_eq!(
        char_idx_at_visual_offset(slice, last_char, -2, 0, &text_fmt, &TextAnnotations::default(),)
            .0,
        0
    );
    assert_eq!(
        char_idx_at_visual_offset(
            slice,
            softwrapped_text.len() + last_char,
            -2,
            0,
            &text_fmt,
            &TextAnnotations::default(),
        )
        .0,
        softwrapped_text.len()
    );

    assert_eq!(
        char_idx_at_visual_offset(
            slice,
            softwrapped_text.len() + last_char,
            -5,
            0,
            &text_fmt,
            &TextAnnotations::default(),
        )
        .0,
        0
    );
}
