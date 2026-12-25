//! Compact serde encoding for the cells in a render diff.
//!
//! Ratatui serializes colors as strings, and parsing them dominates the client's decode time.

use ratatui::buffer::Cell;
use ratatui::buffer::CellDiffOption;
use ratatui::style::Color;
use ratatui::style::Modifier;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use serde::de::Error;

/// Named colors by packed value, the inverse of the named arms of [`pack_color`].
///
/// They stay distinct from the same indexed colors so a decoded cell equals the server's.
const NAMED: [Color; 17] = [
    Color::Reset,
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

/// Symbol, foreground, background, underline color, modifier bits and diff option.
///
/// The deprecated `Cell::skip` is left out: a diff never yields a cell that it hides.
type PackedCell<S> = (S, u32, u32, u32, u16, Option<CellDiffOption>);

fn pack_color(color: Color) -> u32 {
    match color {
        Color::Reset => 0,
        Color::Black => 1,
        Color::Red => 2,
        Color::Green => 3,
        Color::Yellow => 4,
        Color::Blue => 5,
        Color::Magenta => 6,
        Color::Cyan => 7,
        Color::Gray => 8,
        Color::DarkGray => 9,
        Color::LightRed => 10,
        Color::LightGreen => 11,
        Color::LightYellow => 12,
        Color::LightBlue => 13,
        Color::LightMagenta => 14,
        Color::LightCyan => 15,
        Color::White => 16,
        Color::Indexed(index) => u32::from_be_bytes([0, 0, 1, index]),
        Color::Rgb(r, g, b) => u32::from_be_bytes([1, r, g, b]),
    }
}

fn unpack_color(packed: u32) -> Option<Color> {
    match packed.to_be_bytes() {
        [0, 0, 0, named] => NAMED.get(usize::from(named)).copied(),
        [0, 0, 1, index] => Some(Color::Indexed(index)),
        [1, r, g, b] => Some(Color::Rgb(r, g, b)),
        _ => None,
    }
}

pub(crate) fn serialize<S: Serializer>(cell: &Cell, serializer: S) -> Result<S::Ok, S::Error> {
    let packed: PackedCell<&str> = (
        cell.symbol(),
        pack_color(cell.fg),
        pack_color(cell.bg),
        pack_color(cell.underline_color),
        cell.modifier.bits(),
        // The default as `None` takes one byte instead of the variant's name.
        (cell.diff_option != CellDiffOption::None).then_some(cell.diff_option),
    );
    packed.serialize(serializer)
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Cell, D::Error> {
    let (symbol, fg, bg, underline_color, modifier, diff_option) =
        PackedCell::<String>::deserialize(deserializer)?;
    let color = |packed| {
        unpack_color(packed)
            .ok_or_else(|| D::Error::custom(format_args!("invalid packed color {packed:#x}")))
    };

    let mut cell = Cell::default();
    cell.set_symbol(&symbol);
    cell.fg = color(fg)?;
    cell.bg = color(bg)?;
    cell.underline_color = color(underline_color)?;
    cell.modifier = Modifier::from_bits_retain(modifier);
    cell.diff_option = diff_option.unwrap_or_default();
    Ok(cell)
}

#[cfg(test)]
mod tests;
