use keydo_core::Tendril;
use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::line_ending::LineEnding;
use keydo_core::line_ending::get_line_ending_of_str;
use keydo_core::line_ending::normalize_line_endings;
use keydo_core::line_ending::rope_end_without_line_ending;
use keydo_core::register_action;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::error::with_causes;
use ropey::Rope;
use ropey::RopeSlice;

use crate::ClipboardCache;
use crate::ClipboardTarget;
use crate::YankRegister;
use crate::provider;
use crate::provider::ClipboardError;

/// Where pasted text lands relative to each selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastePlacement {
    /// After the selection, or on the line below it when the yank covered whole lines.
    After,
    /// Before the selection, or on the line above it when the yank covered whole lines.
    Before,
    /// Over the selection, replacing it.
    Replace,
}

/// Where the pasted text is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasteSource {
    /// keydo's own register, in this process.
    Register,
    /// One of the system's selections, off-thread.
    System(ClipboardTarget),
}

/// Define a paste action that inserts `$source`'s text at `$placement`.
macro_rules! paste_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $source:expr, $placement:expr) => {
        pub struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Clipboard";
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        const _: () = {
            fn handler(
                editor: &mut Editor,
                _payload: &(),
                ctx: &mut CtxMut<'_, Of<Editor>>,
            ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
                paste_from(editor, ctx, $source, $placement);
                Ok(WidgetActionOutcome::done())
            }

    register_action!($action, in *, handler);
        };
    };
}

paste_action!(
    PasteAfter,
    "keydo_clipboard.paste_after",
    "Paste After",
    "Insert the yank register after the selection.",
    PasteSource::Register,
    PastePlacement::After
);

paste_action!(
    PasteBefore,
    "keydo_clipboard.paste_before",
    "Paste Before",
    "Insert the yank register before the selection.",
    PasteSource::Register,
    PastePlacement::Before
);

paste_action!(
    ReplaceWithYankedText,
    "keydo_clipboard.replace_with_yanked_text",
    "Replace with Yanked Text",
    "Replace the selection with the yank register.",
    PasteSource::Register,
    PastePlacement::Replace
);

paste_action!(
    PasteSystemClipboardAfter,
    "keydo_clipboard.paste_system_clipboard_after",
    "Paste System Clipboard After",
    "Insert the system clipboard's contents after the selection.",
    PasteSource::System(ClipboardTarget::System),
    PastePlacement::After
);

paste_action!(
    PasteSystemClipboardBefore,
    "keydo_clipboard.paste_system_clipboard_before",
    "Paste System Clipboard Before",
    "Insert the system clipboard's contents before the selection.",
    PasteSource::System(ClipboardTarget::System),
    PastePlacement::Before
);

paste_action!(
    ReplaceWithSystemClipboard,
    "keydo_clipboard.replace_with_system_clipboard",
    "Replace with System Clipboard",
    "Replace the selection with the system clipboard's contents.",
    PasteSource::System(ClipboardTarget::System),
    PastePlacement::Replace
);

paste_action!(
    PastePrimaryClipboardAfter,
    "keydo_clipboard.paste_primary_clipboard_after",
    "Paste Primary Clipboard After",
    "Insert the primary clipboard's contents after the selection.",
    PasteSource::System(ClipboardTarget::Primary),
    PastePlacement::After
);

paste_action!(
    PastePrimaryClipboardBefore,
    "keydo_clipboard.paste_primary_clipboard_before",
    "Paste Primary Clipboard Before",
    "Insert the primary clipboard's contents before the selection.",
    PasteSource::System(ClipboardTarget::Primary),
    PastePlacement::Before
);

paste_action!(
    ReplaceWithPrimaryClipboard,
    "keydo_clipboard.replace_with_primary_clipboard",
    "Replace with Primary Clipboard",
    "Replace the selection with the primary clipboard's contents.",
    PasteSource::System(ClipboardTarget::Primary),
    PastePlacement::Replace
);

fn paste_from(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    source: PasteSource,
    placement: PastePlacement,
) {
    match source {
        PasteSource::Register => paste_register(editor, ctx, placement),
        PasteSource::System(target) => paste_system(editor, ctx, target, placement),
    }
}

fn paste_register(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    placement: PastePlacement,
) {
    let Some((values, linewise)) = ctx.read_global_extensions().and_then(|globals| {
        let register = globals.get::<YankRegister>()?;
        Some((register.values().to_vec(), register.is_linewise()))
    }) else {
        return;
    };

    paste(editor, &values, linewise, placement, ctx.runtime());
}

/// What is on the system clipboard, read on the main loop, or what keydo last put there when it
/// cannot be read. Empty when there is nothing.
///
/// Blocking on purpose. A paste is one operation from the user's side, and letting the editor run
/// on while the read is in flight means the text lands wherever the cursor drifted to. The read is
/// bounded by `READ_TIMEOUT` so a wedged selection owner cannot hold the loop.
pub fn read_system_clipboard(ctx: &mut CtxMut<'_, Of<Editor>>, target: ClipboardTarget) -> String {
    match provider().read(target) {
        Ok(text) => {
            // Keeps the fallback current for the next read that cannot reach the system.
            if let Some(mut globals) = ctx.write_global_extensions() {
                globals.get_or_default::<ClipboardCache>().set(target, text.clone());
            }
            text
        }
        Err(ClipboardError::ReadingNotSupported { provider }) => {
            // The normal state of every SSH session, not a failure worth surfacing.
            tracing::debug!(
                "{provider} does not support reading the clipboard; pasting the local cache"
            );
            cached(ctx.read_only(), target)
        }
        Err(err) => {
            tracing::error!(
                provider = %provider().name(),
                fallback = "the local cache",
                "Could not read the clipboard: {}",
                with_causes(&err)
            );
            cached(ctx.read_only(), target)
        }
    }
}

fn paste_system(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    target: ClipboardTarget,
    placement: PastePlacement,
) {
    let text = read_system_clipboard(ctx, target);
    if text.is_empty() {
        return;
    }

    let linewise = get_line_ending_of_str(&text).is_some();
    paste(editor, &[text], linewise, placement, ctx.runtime());
}

/// What keydo last put on `target`, for the providers that cannot read it back.
fn cached(ctx: Ctx<'_, Of<Editor>>, target: ClipboardTarget) -> String {
    ctx.read_global_extensions()
        .and_then(|globals| Some(globals.get::<ClipboardCache>()?.get(target).to_string()))
        .unwrap_or_default()
}

fn paste(
    editor: &mut Editor,
    values: &[String],
    linewise: bool,
    placement: PastePlacement,
    runtime: &GlobalRuntime,
) {
    let transaction = {
        let buffer = editor.document().buffer().read();
        plan(
            buffer.rope(),
            editor.document().selection(),
            values,
            linewise,
            placement,
            buffer.line_ending(),
        )
    };

    let Some(transaction) = transaction else {
        return;
    };
    editor.apply_change(transaction, runtime);
}

/// Plan the insert of `values` into `selection`, one value per range.
fn plan(
    rope: &Rope,
    selection: &Selection,
    values: &[String],
    linewise: bool,
    placement: PastePlacement,
    line_ending: LineEnding,
) -> Option<Transaction> {
    let fallback = values.last()?;
    if values.iter().all(String::is_empty) {
        return None;
    }

    let slice = rope.slice(..);
    let break_len = line_ending.as_str().chars().count();

    let mut changes = Vec::with_capacity(selection.len());
    let mut pasted = Vec::with_capacity(selection.len());
    // Each change shifts everything after it, so the pasted text's final position is its original
    // one plus what the earlier changes added or removed.
    let mut shift: isize = 0;

    for (index, range) in selection.iter().enumerate() {
        let value = values.get(index).unwrap_or(fallback);
        let (from, to) = replaced_range(slice, range, linewise, placement);
        let opens_line = opens_the_last_line(slice, from, linewise, placement);
        let text = pasted_text(value, opens_line, line_ending);

        let inserted = text.chars().count();
        let start = (from as isize + shift) as usize;
        // A break that opened the last line ends the line above rather than starting the paste.
        let selected = if opens_line { start + break_len } else { start };

        pasted.push(Range::new(selected, start + inserted));
        shift += inserted as isize - (to - from) as isize;
        changes.push((from, to, Some(text)));
    }

    let mut pasted: Selection = pasted.into_iter().collect();
    pasted.set_primary_index(selection.primary_index().min(pasted.len() - 1));

    Some(Transaction::change(rope, changes.into_iter()).with_selection(pasted))
}

/// The span a paste overwrites. Empty unless the paste replaces the selection.
fn replaced_range(
    slice: RopeSlice,
    range: &Range,
    linewise: bool,
    placement: PastePlacement,
) -> (usize, usize) {
    match placement {
        PastePlacement::Replace => (range.from(), range.to()),
        PastePlacement::Before if linewise => {
            let start = slice.line_to_char(range.line_range(slice).0);
            (start, start)
        }
        PastePlacement::Before => (range.from(), range.from()),
        PastePlacement::After if linewise => {
            // `len_lines()` addresses the position just past the last line, which is where a
            // paste below the final line belongs.
            let below = (range.line_range(slice).1 + 1).min(slice.len_lines());
            let start = slice.line_to_char(below);
            (start, start)
        }
        PastePlacement::After => (range.to(), range.to()),
    }
}

/// Whether a paste at `from` has to open a line before it can land on one.
fn opens_the_last_line(
    slice: RopeSlice,
    from: usize,
    linewise: bool,
    placement: PastePlacement,
) -> bool {
    linewise
        && placement == PastePlacement::After
        && from == slice.len_chars()
        && from > 0
        && rope_end_without_line_ending(&slice) == from
}

/// `value` as it should reach the buffer, in the buffer's own line endings.
fn pasted_text(value: &str, opens_line: bool, line_ending: LineEnding) -> Tendril {
    let value = normalize_line_endings(value, line_ending);

    if opens_line {
        Tendril::from(format!("{}{}", line_ending.as_str(), value))
    } else {
        Tendril::from(value.as_ref())
    }
}

#[cfg(test)]
mod test {
    use keydo_core::selection::Selection;
    use ropey::Rope;

    use super::*;

    /// The document after pasting `values` into `selection`.
    fn paste_into(
        text: &str,
        selection: Selection,
        values: &[&str],
        placement: PastePlacement,
    ) -> String {
        pasted(text, selection, values, placement).0
    }

    /// The document and selection after pasting `values` into `selection`.
    fn pasted(
        text: &str,
        selection: Selection,
        values: &[&str],
        placement: PastePlacement,
    ) -> (String, Selection) {
        let rope = Rope::from(text);
        let values: Vec<String> = values.iter().map(|value| value.to_string()).collect();
        let linewise =
            !values.is_empty() && values.iter().all(|v| get_line_ending_of_str(v).is_some());

        let transaction =
            plan(&rope, &selection, &values, linewise, placement, LineEnding::LF).expect("a paste");

        let mut document = rope.clone();
        transaction.apply(&mut document);
        let selection = transaction.selection().expect("a pasted selection").clone();

        (document.to_string(), selection)
    }

    /// The text each range of `selection` covers in `text`.
    fn selected(text: &str, selection: &Selection) -> Vec<String> {
        let rope = Rope::from(text);
        let slice = rope.slice(..);
        selection.iter().map(|range| range.fragment(slice).into_owned()).collect()
    }

    #[test]
    fn charwise_paste_lands_on_either_side_of_the_selection() {
        let selection = Selection::single(2, 5);

        assert_eq!(
            paste_into("aabbbcc", selection.clone(), &["X"], PastePlacement::After),
            "aabbbXcc"
        );
        assert_eq!(
            paste_into("aabbbcc", selection.clone(), &["X"], PastePlacement::Before),
            "aaXbbbcc"
        );
        assert_eq!(paste_into("aabbbcc", selection, &["X"], PastePlacement::Replace), "aaXcc");
    }

    #[test]
    fn a_bare_cursor_covers_the_grapheme_under_it() {
        // A bare cursor arrives already covering its grapheme, so pasting after it goes
        // after that character and replacing overwrites it.
        let cursor = Selection::single(1, 2);

        assert_eq!(paste_into("abc", cursor.clone(), &["X"], PastePlacement::After), "abXc");
        assert_eq!(paste_into("abc", cursor.clone(), &["X"], PastePlacement::Before), "aXbc");
        assert_eq!(paste_into("abc", cursor, &["X"], PastePlacement::Replace), "aXc");
    }

    #[test]
    fn an_empty_range_pastes_around_the_position_and_replaces_nothing() {
        // At the end of the buffer the range stays empty. Pasting still inserts;
        // replacing has nothing to overwrite.
        let eof = Selection::point(3);

        assert_eq!(paste_into("abc", eof.clone(), &["X"], PastePlacement::After), "abcX");
        assert_eq!(paste_into("abc", eof.clone(), &["X"], PastePlacement::Before), "abcX");
        assert_eq!(paste_into("abc", eof, &["X"], PastePlacement::Replace), "abcX");
    }

    #[test]
    fn linewise_paste_opens_its_own_line() {
        let cursor = Selection::point(6);

        assert_eq!(
            paste_into("one\ntwo\nthree\n", cursor.clone(), &["new\n"], PastePlacement::After),
            "one\ntwo\nnew\nthree\n"
        );
        assert_eq!(
            paste_into("one\ntwo\nthree\n", cursor, &["new\n"], PastePlacement::Before),
            "one\nnew\ntwo\nthree\n"
        );
    }

    #[test]
    fn linewise_paste_below_the_last_line_breaks_it_first() {
        // Without the break the pasted line would be glued onto the end of `two`.
        assert_eq!(
            paste_into("one\ntwo", Selection::point(5), &["new\n"], PastePlacement::After),
            "one\ntwo\nnew\n"
        );
    }

    #[test]
    fn each_cursor_gets_its_own_value() {
        let selection = Selection::point(0).push(Range::point(4));

        assert_eq!(
            paste_into("ab\ncd\n", selection, &["1", "2"], PastePlacement::Before),
            "1ab\nc2d\n"
        );
    }

    #[test]
    fn extra_cursors_reuse_the_last_value() {
        let selection = Selection::point(0).push(Range::point(4));

        assert_eq!(paste_into("ab\ncd\n", selection, &["X"], PastePlacement::Before), "Xab\ncXd\n");
    }

    #[test]
    fn pasted_line_endings_follow_the_buffer() {
        assert_eq!(pasted_text("one\r\ntwo\r\n", false, LineEnding::LF).as_str(), "one\ntwo\n");
    }

    #[test]
    fn the_selection_lands_on_the_pasted_text() {
        // Like helix: the paste is selected, so it can be operated on straight away.
        for placement in [PastePlacement::After, PastePlacement::Before, PastePlacement::Replace] {
            let (document, selection) =
                pasted("aabbbcc", Selection::single(2, 5), &["XY"], placement);

            assert_eq!(selected(&document, &selection), ["XY"], "{placement:?}");
        }
    }

    #[test]
    fn every_cursor_selects_its_own_paste() {
        let (document, selection) = pasted(
            "ab\ncd\n",
            Selection::point(0).push(Range::point(4)),
            &["1", "22"],
            PastePlacement::Before,
        );

        assert_eq!(document, "1ab\nc22d\n");
        assert_eq!(selected(&document, &selection), ["1", "22"]);
    }

    #[test]
    fn a_linewise_paste_selects_the_lines_it_added() {
        let (document, selection) =
            pasted("one\ntwo\n", Selection::point(0), &["new\n"], PastePlacement::After);

        assert_eq!(document, "one\nnew\ntwo\n");
        assert_eq!(selected(&document, &selection), ["new\n"]);
    }

    #[test]
    fn the_break_that_opens_the_last_line_is_not_part_of_the_selection() {
        // The break ends `two`; only the pasted line itself is the paste.
        let (document, selection) =
            pasted("one\ntwo", Selection::point(5), &["new\n"], PastePlacement::After);

        assert_eq!(document, "one\ntwo\nnew\n");
        assert_eq!(selected(&document, &selection), ["new\n"]);
    }
}
