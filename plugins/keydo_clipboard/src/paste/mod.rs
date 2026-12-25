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
mod tests;
