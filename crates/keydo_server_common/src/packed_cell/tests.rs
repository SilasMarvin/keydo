use std::num::NonZeroU16;

use super::*;
use crate::BufferCellUpdate;

fn round_trip(cell: Cell) -> usize {
    let update = BufferCellUpdate { x: 3, y: 7, cell };
    let bytes = rmp_serde::to_vec(&update).unwrap();
    // Read as the transport does, which cannot lend out borrowed strings.
    let decoded: BufferCellUpdate = rmp_serde::from_read(bytes.as_slice()).unwrap();
    assert_eq!(decoded, update);
    bytes.len()
}

#[test]
fn every_color_round_trips_to_a_distinct_value() {
    let rgb = [(0, 0, 0), (0, 0, 1), (0, 1, 0), (1, 0, 0), (18, 52, 86), (255, 255, 255)];
    let colors: Vec<Color> = NAMED
        .into_iter()
        .chain((0..=u8::MAX).map(Color::Indexed))
        .chain(rgb.map(|(r, g, b)| Color::Rgb(r, g, b)))
        .collect();
    let mut seen = Vec::new();
    for color in colors {
        let packed = pack_color(color);
        assert_eq!(unpack_color(packed), Some(color));
        assert!(!seen.contains(&packed), "{color:?} shares {packed:#x}");
        seen.push(packed);
    }
}

#[test]
fn unknown_colors_are_rejected() {
    for packed in [17, 0xff, 0x200, 0x1_0000, 0x0200_0000, u32::MAX] {
        assert_eq!(unpack_color(packed), None, "{packed:#x}");
    }
    let bytes = rmp_serde::to_vec(&(0, 0, ("a", 17, 0, 0, 0, None::<CellDiffOption>))).unwrap();
    let error = rmp_serde::from_read::<_, BufferCellUpdate>(bytes.as_slice()).unwrap_err();
    assert!(error.to_string().contains("invalid packed color 0x11"), "{error}");
}

#[test]
fn cells_round_trip_with_every_style_field() {
    let mut cell = Cell::default();
    cell.set_symbol("👩‍👩‍👧‍👦");
    cell.fg = Color::Rgb(1, 2, 3);
    cell.bg = Color::Indexed(1);
    cell.underline_color = Color::Red;
    cell.modifier = Modifier::all();
    for diff_option in [
        CellDiffOption::None,
        CellDiffOption::Skip,
        CellDiffOption::AlwaysUpdate,
        CellDiffOption::ForcedWidth(NonZeroU16::new(2).unwrap()),
    ] {
        cell.diff_option = diff_option;
        round_trip(cell.clone());
    }
}

#[test]
fn plain_cells_stay_small() {
    // Two array headers, the position, a two-byte symbol and one byte for each other field.
    assert_eq!(round_trip(Cell::new("a")), 11);
}
