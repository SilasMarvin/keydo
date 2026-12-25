//! What was typed in insert mode, read off the text around where typing began.

use keydo_core::buffer::core::Buffer;
use keydo_core::mark::MarkId;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::selection::Selection;
use keydo_core::transaction::Assoc;
use keydo_stdx::range::Range as Span;

use crate::change::Typed;
use crate::text::Text;

/// The marks of [`TypingPlace`]s.
struct TypingMarks;

impl MarkNamespace for TypingMarks {
    const NAME: &'static str = "keydo_vim_movement.typing";
    type Payload = ();
}

/// Where the primary cursor began typing. Marks hold it, as other edits can move it meanwhile.
pub(crate) struct TypingPlace {
    began: MarkId,
    /// The start of the line, growing over text inserted there.
    line: MarkId,
    line_end: MarkId,
    /// The line's text before and after the cursor, unless another cursor typed there too.
    around: Option<(String, String)>,
}

impl TypingPlace {
    pub(crate) fn mark(buffer: &mut Buffer, selection: &Selection) -> Self {
        let at = selection.primary().head;
        let text = Text::new(buffer.rope().slice(..)).while_typing();
        let line = text.line_of(at);
        // Text deleted from between `\r` and `\n` leaves the cursor inside a line's end.
        let (start, end) = (text.line_start(line), text.line_end(line).max(at));
        let on_line = selection.iter().filter(|range| text.line_of(range.head) == line).count();
        let around = (on_line == 1).then(|| (text.string(start, at), text.string(at, end)));

        let marks = buffer.marks_mut().get_mut::<TypingMarks>();
        let before = MarkOptions::new().with_start_assoc(Assoc::Before).with_undo_restore(false);
        let mut mark = |at, options| marks.insert_with(Span { start: at, end: at }, options, ());
        Self {
            began: mark(at, before),
            line: mark(start, before.with_end_assoc(Assoc::After)),
            line_end: mark(end, before),
            around,
        }
    }

    pub(crate) fn unmark(&self, buffer: &mut Buffer) {
        let marks = buffer.marks_mut().get_mut::<TypingMarks>();
        for mark in [self.began, self.line, self.line_end] {
            marks.remove(mark);
        }
    }

    /// What has been typed, with the primary cursor now at `cursor`.
    pub(crate) fn typed(&self, buffer: &Buffer, cursor: usize) -> Option<Typed> {
        let place = |mark| Some(buffer.marks().resolve(mark)?.range);
        let (began, line, line_end) =
            (place(self.began)?.start, place(self.line)?, place(self.line_end)?.start);
        let text = Text::new(buffer.rope().slice(..)).while_typing();
        let Some((before, after)) = &self.around else {
            let text = text.string(began.min(cursor), cursor);
            return Some(Typed { text, ..Typed::default() });
        };

        let same_from = |from: usize| {
            let now = text.slice().chars_at(from).take(cursor.saturating_sub(from));
            now.zip(before.chars()).take_while(|(now, before)| now == before).count()
        };
        // What grew at the line's start is another edit's when the line's own text follows it.
        // After indentation alone it is rather an `Enter`, which breaks such a line at its start.
        let is_enter = before.chars().all(char::is_whitespace)
            && text.string(line.start, line.end).contains('\n');
        let from = if same_from(line.end) > 0 && !is_enter { line.end } else { line.start };
        let began = began.min(cursor).max(from);
        let left = text.string(from, began);
        // Another edit's line break leaves the line's old text between it and the cursor.
        let broken_by_enter = left
            .rsplit_once('\n')
            .is_some_and(|(_, last)| last.trim().is_empty() || !before.ends_with(last));
        let (start, deleted): (usize, String) = if broken_by_enter {
            // `Enter` took the mark along, with the whitespace before it.
            let kept = same_from(from);
            (from + kept, before.chars().skip(kept).collect())
        } else {
            // Text that is not the line's old start was changed by another edit, not deleted back.
            (began, before.strip_prefix(left.as_str()).unwrap_or_default().to_owned())
        };
        let typed = text.string(start.min(cursor), cursor);
        // `Enter` would drop the whitespace again.
        let is_trimmed = typed.starts_with(['\n', '\r']) && deleted.trim().is_empty();
        let deleted_before = if is_trimmed { 0 } else { deleted.chars().count() };

        // `Enter` can also put what follows the cursor on a line of its own.
        let has_enter = typed.contains('\n');
        let counts = |ch: &char| !has_enter || !ch.is_whitespace();
        let left = text.string(cursor, line_end.max(cursor)).chars().filter(counts).count();
        let deleted_after = after.chars().filter(counts).count().saturating_sub(left);
        Some(Typed { text: typed, deleted_before, deleted_after })
    }
}
