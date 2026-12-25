use std::sync::Arc;

use keydo_core::action::ActionId;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_jump_list::list::JumpList;
use ropey::Rope;

use super::*;

/// Runs `mode`'s prompt over "one two one" with `pattern` and presses Enter, returning how many
/// jumps that made.
fn jumps_after(mode: PromptMode, pattern: &str) -> usize {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "searched".into() },
        Rope::from_str("one two one\n"),
        None,
    );
    let mut stage =
        Stage::new(engine::env(EditorConfig::default()), buffer, Arc::new(NoopDispatchSink));
    stage.act(|editor: &mut Editor, ctx| open(editor, ctx, mode).expect("the prompt opens"));
    stage.act(|prompt: &mut SearchPrompt, ctx| {
        prompt.input.set_text(pattern);
        prompt.run(ctx);
        prompt.commit(&(), ctx).expect("the search commits")
    });
    let extensions = stage.window().read_extensions().expect("unlocked");
    extensions.get::<JumpList>().map_or(0, JumpList::len)
}

/// Searches "one two one" for `pattern` as part of a command that `then` finishes and
/// `cancelled` drops, ending with `Enter` or else `Esc`. Gives which of them ran.
fn command_after(pattern: &str, enter: bool) -> Vec<ActionId> {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "searched".into() },
        Rope::from_str("one two one\n"),
        None,
    );
    let sent = Arc::new(Recorder::default());
    let mut stage = Stage::new(engine::env(EditorConfig::default()), buffer, sent.clone());
    stage.act(|editor: &mut Editor, ctx| {
        let command = SearchCommand {
            direction: Direction::Forward,
            count: 1,
            preview: |_, found| Selection::single(found.start, found.end),
            then: ActionInvocation::of::<GotoNextMatch>(()),
            cancelled: ActionInvocation::of::<GotoPrevMatch>(()),
        };
        open_for(editor, ctx, command);
    });
    stage.act(|prompt: &mut SearchPrompt, ctx| {
        prompt.input.set_text(pattern);
        prompt.run(ctx);
        if enter { prompt.commit(&(), ctx) } else { prompt.cancel(&(), ctx) }
            .expect("the prompt closes")
    });
    let unmoved = Selection::point(0);
    stage.act(|editor: &mut Editor, _| {
        assert_eq!(editor.document().selection().primary().from(), unmoved.primary().from());
    });
    sent.take_actions().iter().map(ActionInvocation::action).collect()
}

#[test]
fn a_commands_search_runs_what_finishes_or_drops_it() {
    let (then, cancelled) = (ActionId::of::<GotoNextMatch>(), ActionId::of::<GotoPrevMatch>());
    assert_eq!(command_after("two", true), [then]);
    assert_eq!(command_after("three", true), [cancelled]);
    assert_eq!(command_after("", true), [cancelled], "there is no last search to repeat");
    assert_eq!(command_after("two", false), [cancelled]);
}

const SEARCH: PromptMode = PromptMode::Search(Direction::Forward);

#[test]
fn a_search_that_matches_records_a_jump() {
    assert_eq!(jumps_after(SEARCH, "two"), 1);
}

#[test]
fn a_search_that_goes_nowhere_records_nothing() {
    assert_eq!(jumps_after(SEARCH, ""), 0);
    assert_eq!(jumps_after(SEARCH, "("), 0);
    assert_eq!(jumps_after(SEARCH, "three"), 0);
}

#[test]
fn reshaping_the_selection_records_nothing() {
    assert_eq!(jumps_after(PromptMode::Select, "o"), 0);
    assert_eq!(jumps_after(PromptMode::Split, "o"), 0);
    assert_eq!(jumps_after(PromptMode::Keep { remove: false }, "o"), 0);
    assert_eq!(jumps_after(PromptMode::Keep { remove: true }, "x"), 0);
}

#[test]
fn word_bounded_wraps_only_word_adjacent_ends() {
    // A bare word gets `\b` on both ends.
    assert_eq!(word_bounded(&regex::escape("foo"), "foo"), r"\bfoo\b");
    // Punctuation ends are not word boundaries.
    assert_eq!(word_bounded(&regex::escape("(x"), "(x"), r"\(x\b");
    assert_eq!(word_bounded(&regex::escape("x)"), "x)"), r"\bx\)");
    // Regex metacharacters in the selection are escaped, not interpreted.
    assert_eq!(word_bounded(&regex::escape("a.b"), "a.b"), r"\ba\.b\b");
}
