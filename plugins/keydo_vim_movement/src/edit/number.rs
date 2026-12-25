//! Adding to numbers.

use keydo_core::movement::increment;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::editor::Editor;

use crate::carets::with_text;
use crate::edit::Edit;
use crate::edit::apply;
use crate::engine::EditorCtx;
use crate::engine::finish_at;
use crate::text::Text;

/// Adds to the number at or after each cursor on its line.
pub(crate) fn add(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    amount: i64,
    cursors: &[usize],
    primary: usize,
) {
    let mut ends = Vec::new();
    let edits: Vec<Edit> = with_text(editor, |text| {
        let edit = |from: &usize| {
            let (start, end) = number_at(text, *from)?;
            let new = increment::integer(&text.string(start, end), amount)?;
            ends.push(end);
            Some((start, end, Some(new)))
        };
        cursors.iter().filter_map(edit).collect()
    });
    if edits.is_empty() {
        return;
    }
    let ends = apply(editor, ctx, edits, &ends, Assoc::After);
    finish_at(editor, ctx, ends.into_iter().map(|end| end - 1), primary);
}

/// The first number on the line that ends after `from`: decimal with its sign, hexadecimal or
/// binary.
fn number_at(text: Text, from: usize) -> Option<(usize, usize)> {
    let line = text.line_of(from);
    let (line_start, line_end) = (text.line_start(line), text.line_end(line));
    let is = |pos: usize, test: fn(&char) -> bool| text.char(pos).is_some_and(|ch| test(&ch));
    let run = |mut pos: usize, test: fn(&char) -> bool| {
        while pos < line_end && is(pos, test) {
            pos += 1;
        }
        pos
    };
    let mut pos = line_start;
    while pos < line_end {
        if !is(pos, char::is_ascii_digit) {
            pos += 1;
            continue;
        }
        let prefixed = |letter: char, test: fn(&char) -> bool| {
            let digits = pos + 2;
            let has_prefix = text.char(pos) == Some('0') && text.char(pos + 1) == Some(letter);
            (has_prefix && is(digits, test)).then(|| run(digits, test))
        };
        let end = prefixed('x', char::is_ascii_hexdigit)
            .or_else(|| prefixed('b', |ch| matches!(ch, '0' | '1')));
        let (start, end) = match end {
            Some(end) => (pos, end),
            None => {
                let signed = pos > line_start && text.char(pos - 1) == Some('-');
                (pos - usize::from(signed), run(pos, char::is_ascii_digit))
            }
        };
        if end > from {
            return Some((start, end));
        }
        pos = end;
    }
    None
}
