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
mod tests {
    use std::sync::Arc;

    use keydo_core::config::EditorConfig;
    use keydo_core::syntax::LanguageRegistry;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::Recorder;
    use keydo_core::test::runtime::Stage;
    use keydo_core::transaction::Transaction;
    use keydo_jump_list::list::JumpList;
    use ropey::Rope;

    use super::*;

    const ALL: [(usize, usize); 4] = [(2, 9), (4, 6), (12, 14), (17, 17)];

    fn buffer(ranges: &[(usize, usize)]) -> Buffer {
        let text = Rope::from("0123456789\n123456789\n");
        let mut buffer = Buffer::builder().from_rope("test", text).build().expect("a buffer");
        crate::diagnostic::tests::mark(&mut buffer, ranges);
        buffer
    }

    #[track_caller]
    fn goes(from: Range, goto: Goto, to: Range) {
        assert_eq!(target(&buffer(&ALL), from, goto), Some(to));
    }

    #[test]
    fn next_and_previous_stop_at_every_diagnostic_and_go_around() {
        let mut at = Range::new(0, 1);
        for (from, to) in ALL.into_iter().chain([ALL[0]]) {
            goes(at, Goto::Next, Range::new(from, to));
            at = Range::new(from, to);
        }
        for (from, to) in ALL.into_iter().rev().chain([ALL[3]]) {
            goes(at, Goto::Prev, Range::new(to, from));
            at = Range::new(to, from);
        }
    }

    #[test]
    fn the_cursor_of_another_selection_is_where_to_go_from() {
        goes(Range::new(0, 11), Goto::Next, Range::new(12, 14));
        goes(Range::new(0, 11), Goto::Prev, Range::new(6, 4));
    }

    #[test]
    fn first_and_last_do_not_depend_on_the_cursor() {
        goes(Range::new(12, 13), Goto::First, Range::new(2, 9));
        goes(Range::new(0, 1), Goto::Last, Range::new(17, 17));
    }

    #[test]
    fn a_diagnostic_whose_text_is_gone_is_passed_over() {
        let mut buffer = buffer(&[(2, 4), (12, 14)]);
        let deleted = Transaction::change(buffer.rope(), [(1, 5, None)].into_iter());
        let base = buffer.history().mutation_epoch();
        buffer.apply(deleted.changes(), base, &LanguageRegistry::default()).expect("edit");
        assert_eq!(target(&buffer, Range::new(0, 1), Goto::Next), Some(Range::new(8, 10)));
    }

    #[test]
    fn a_diagnostic_that_starts_inside_a_character_is_passed() {
        let text = Rope::from("ae\u{301}b cd");
        let mut buffer = Buffer::builder().from_rope("test", text).build().expect("a buffer");
        crate::diagnostic::tests::mark(&mut buffer, &[(2, 3), (5, 6)]);
        let first = target(&buffer, Range::new(0, 1), Goto::Next).expect("a diagnostic");
        assert_eq!(first, Range::new(1, 3));
        assert_eq!(target(&buffer, first, Goto::Next), Some(Range::new(5, 6)));
    }

    fn stage(ranges: &[(usize, usize)], sent: &Arc<Recorder>) -> Stage {
        let env = runtime::env(EditorConfig::default());
        Stage::new(env, buffer(ranges), Arc::clone(sent) as _)
    }

    #[test]
    fn a_jump_selects_the_diagnostic_and_is_put_on_the_jump_list() {
        let mut stage = stage(&ALL, &Arc::default());
        let selected = stage.act(|editor: &mut Editor, ctx| {
            jump(editor, Goto::First, ctx).expect("a jump");
            editor.document().selection().primary()
        });
        assert_eq!(selected, Range::new(2, 9));
        let extensions = stage.window().read_extensions().expect("unlocked");
        assert_eq!(extensions.get::<JumpList>().map(JumpList::len), Some(1));
    }

    #[test]
    fn a_file_without_diagnostics_says_so() {
        let sent = Arc::default();
        stage(&[], &sent).act(|editor: &mut Editor, ctx| {
            jump(editor, Goto::Next, ctx).expect("no error");
        });
        let info = Notification::info("No diagnostics in this file");
        assert_eq!(sent.take_events::<UserNotification>(), [info]);
    }

    #[test]
    fn there_is_nowhere_to_go_without_diagnostics() {
        assert_eq!(target(&buffer(&[]), Range::new(0, 1), Goto::Next), None);
    }
}
