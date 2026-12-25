//! Jumping between the focused buffer's diagnostics.

use std::cmp::Reverse;

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::core::Buffer;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::diagnostic::Diagnostics;

#[derive(Clone, Copy)]
enum Goto {
    /// After the selected diagnostic or the cursor, or the first when none is.
    Next,
    /// Before the selected diagnostic or the cursor, or the last when none is.
    Prev,
    First,
    Last,
}

/// The range to select, with its cursor at the start when going back.
fn target(buffer: &Buffer, primary: Range, goto: Goto) -> Option<Range> {
    let tree = buffer.marks().get::<Diagnostics>()?;
    let text = buffer.rope().slice(..);
    // Aligned as the selection will be, to tell when one is selected.
    let mut ranges: Vec<Range> = tree
        .iter()
        .filter(|mark| mark.is_valid())
        .map(|mark| Range::new(mark.range.start, mark.range.end).grapheme_aligned(text))
        .collect();
    // Of those that start together, only the longest is stopped at.
    ranges.sort_unstable_by_key(|range| (range.from(), Reverse(range.to())));
    ranges.dedup_by_key(|range| range.from());

    // A jump forward leaves the cursor at a diagnostic's end, past any that start inside it.
    let selected =
        ranges.iter().any(|range| (range.from(), range.to()) == (primary.from(), primary.to()));
    let here = if selected { primary.from() } else { primary.cursor(text) };
    let (first, last) = (ranges.first(), ranges.last());
    match goto {
        Goto::Next => ranges.iter().find(|range| range.from() > here).or(first).copied(),
        Goto::Prev => {
            ranges.iter().rfind(|range| range.from() < here).or(last).map(|range| range.flip())
        }
        Goto::First => first.copied(),
        Goto::Last => last.copied(),
    }
}

fn jump(
    editor: &mut Editor,
    goto: Goto,
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let target = {
        let buffer = editor.document().buffer().read();
        target(&buffer, editor.document().selection().primary(), goto)
    };
    match target {
        Some(range) => keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
            editor.set_selection(Selection::single(range.anchor, range.head));
        }),
        None => ctx
            .dispatch()
            .dispatch_event::<UserNotification>(Notification::info("No diagnostics in this file")),
    }
    Ok(WidgetActionOutcome::done())
}

/// An action that jumps to a diagnostic.
macro_rules! goto_diagnostic {
    ($action:ident, $handler:ident, $goto:expr, $id:literal, $title:literal, $desc:literal) => {
        pub struct $action;

        impl Action for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "LSP";
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        register_action!($action, in *, $handler);

        fn $handler(
            editor: &mut Editor,
            _: &(),
            ctx: &mut CtxMut<'_, Of<Editor>>,
        ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
            jump(editor, $goto, ctx)
        }
    };
}

goto_diagnostic!(
    GotoNextDiagnostic,
    next_diagnostic,
    Goto::Next,
    "keydo_lsp.goto_next_diagnostic",
    "Go to Next Diagnostic",
    "Select the next diagnostic in the focused editor, going around at the end."
);

goto_diagnostic!(
    GotoPrevDiagnostic,
    prev_diagnostic,
    Goto::Prev,
    "keydo_lsp.goto_prev_diagnostic",
    "Go to Previous Diagnostic",
    "Select the previous diagnostic in the focused editor, going around at the start."
);

goto_diagnostic!(
    GotoFirstDiagnostic,
    first_diagnostic,
    Goto::First,
    "keydo_lsp.goto_first_diagnostic",
    "Go to First Diagnostic",
    "Select the first diagnostic in the focused editor."
);

goto_diagnostic!(
    GotoLastDiagnostic,
    last_diagnostic,
    Goto::Last,
    "keydo_lsp.goto_last_diagnostic",
    "Go to Last Diagnostic",
    "Select the last diagnostic in the focused editor."
);

#[cfg(test)]
mod tests;
