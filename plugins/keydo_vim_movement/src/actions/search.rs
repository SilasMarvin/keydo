//! Searching.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::movement::Direction;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::engine::EditorCtx;
use crate::engine::cancel;
use crate::engine::motion;
use crate::motion::Motion;
use crate::search::go_to_match;
use crate::search::prompt;
use crate::search::search_here;

fn next(editor: &mut Editor, ctx: &mut EditorCtx<'_>, reversed: bool) {
    motion(editor, ctx, Motion::Search { reversed, from_word: false });
}

editor_action!(
    Search,
    "search",
    "Search",
    "Go to the next match of a pattern.",
    "Search",
    |editor, ctx| prompt(editor, ctx, Direction::Forward)
);

editor_action!(
    SearchBackward,
    "search_backward",
    "Search Backward",
    "Go to the previous match of a pattern.",
    "Search",
    |editor, ctx| prompt(editor, ctx, Direction::Backward)
);

editor_action!(
    GotoNextMatch,
    "goto_next_match",
    "Go to Next Match",
    "Go to the next match, the way the last search went.",
    "Search",
    |editor, ctx| next(editor, ctx, false)
);

editor_action!(
    GotoPrevMatch,
    "goto_prev_match",
    "Go to Previous Match",
    "Go to the next match, against the way the last search went.",
    "Search",
    |editor, ctx| next(editor, ctx, true)
);

editor_action!(
    SearchWord,
    "search_word",
    "Search Word",
    "Go to the next place the word under the cursor, or the selected text, is.",
    "Search",
    |editor, ctx| search_here(editor, ctx, Direction::Forward, true)
);

editor_action!(
    SearchWordBackward,
    "search_word_backward",
    "Search Word Backward",
    "Go to the previous place the word under the cursor, or the selected text, is.",
    "Search",
    |editor, ctx| search_here(editor, ctx, Direction::Backward, true)
);

editor_action!(
    SearchPartialWord,
    "search_partial_word",
    "Search Partial Word",
    "Go to the next place the word under the cursor is, inside other words too.",
    "Search",
    |editor, ctx| search_here(editor, ctx, Direction::Forward, false)
);

editor_action!(
    SearchPartialWordBackward,
    "search_partial_word_backward",
    "Search Partial Word Backward",
    "Go to the previous place the word under the cursor is, inside other words too.",
    "Search",
    |editor, ctx| search_here(editor, ctx, Direction::Backward, false)
);

/// Defines an action only the search prompt runs.
macro_rules! prompt_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, |$editor:ident, $ctx:ident| $body:expr) => {
        #[doc = $desc]
        pub(crate) struct $action;

        impl Action for $action {
            const ID: &'static str = concat!("keydo_vim_movement.", $id);
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = "Search";
            const SEARCHABLE: bool = false;
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        const _: () = {
            fn handler(
                $editor: &mut Editor,
                _: &(),
                $ctx: &mut EditorCtx<'_>,
            ) -> anyhow::Result<WidgetActionOutcome<Editor>> {
                $body;
                Ok(WidgetActionOutcome::done())
            }
    register_action!($action, in *, handler);
        };
    };
}

prompt_action!(
    GotoSearchedMatch,
    "goto_searched_match",
    "Go to Searched Match",
    "Finish the command the search prompt was opened for.",
    |editor, ctx| go_to_match(editor, ctx)
);

prompt_action!(
    DropSearch,
    "drop_search",
    "Drop Search",
    "Drop the command the search prompt was opened for.",
    |_editor, ctx| cancel(ctx)
);
