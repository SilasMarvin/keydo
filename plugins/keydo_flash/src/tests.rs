use std::sync::Arc;

use keydo_core::Tendril;
use keydo_core::action::ClaimFlow;
use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::context::Ctx;
use keydo_core::context::Global;
use keydo_core::keymap::KeyChord;
use keydo_core::movement::Movement;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::registrar::PluginRegistrar;
use keydo_core::selection::Selection;
use keydo_core::term::KeyCode;
use keydo_core::term::KeyModifiers;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Plugged;
use keydo_core::test::runtime::Stage;
use keydo_core::theme::ui;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::document::formatter::TextFormat;
use keydo_core::tui::widget::document::layout::LayoutProvider;
use keydo_core::tui::widget::document::layout::LayoutSink;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_core::tui::widget::editor::Editor;
use keydo_jump_list::Location;
use ropey::Rope;

use crate::FlashPlugin;
use crate::Session;
use crate::labels::ALPHABET;

/// A drawn window showing `text`, with the plugin's labels registered to draw.
fn stage(text: &str) -> Stage {
    let mut env = runtime::env(EditorConfig::default());
    Plugged::new(FlashPlugin, &mut env);
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "shown".into() },
        Rope::from_str(text),
        None,
    );
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    stage.draw();
    stage
}

fn select(stage: &mut Stage, anchor: usize, head: usize) {
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::single(anchor, head)));
    stage.draw();
}

/// Labels the words, as the action does before it claims the keys.
fn begin(stage: &mut Stage) -> Arc<Session> {
    stage
        .act(|editor: &mut Editor, ctx| {
            Session::begin(
                editor,
                ctx.area().expect("the editor is shown"),
                ctx.mode(),
                ctx.in_window(),
            )
        })
        .expect("a word on screen")
}

fn key(code: KeyCode) -> KeyChord {
    KeyChord { code, modifiers: KeyModifiers::NONE }
}

fn press(
    stage: &mut Stage,
    session: &Arc<Session>,
    code: KeyCode,
    behaviour: Movement,
) -> ClaimFlow {
    stage.act(|editor: &mut Editor, ctx| session.key(editor, ctx, &key(code), behaviour))
}

/// Types `label` into a jump over the words on screen.
fn jump(stage: &mut Stage, label: &str, behaviour: Movement) {
    let session = begin(stage);
    for typed in label.chars() {
        press(stage, &session, KeyCode::Char(typed), behaviour);
    }
}

fn selection(stage: &mut Stage) -> (usize, usize) {
    stage.act(|editor: &mut Editor, _| {
        let primary = editor.document().selection().primary();
        (primary.anchor, primary.head)
    })
}

fn insert(stage: &Stage, pos: usize, text: &str) {
    let buffer = stage.env().buffers().get(stage.buffer().id()).expect("the shown buffer");
    let mut guard = buffer.write();
    let changes =
        Transaction::change(guard.rope(), [(pos, pos, Some(Tendril::from(text)))].into_iter())
            .changes()
            .clone();
    let epoch = guard.history().mutation_epoch();
    guard
        .apply(&changes, epoch, stage.env().live_config().load().runtime.languages())
        .expect("the edit fits");
}

#[test]
fn every_word_on_screen_is_drawn_with_its_label_over_its_first_two_cells() {
    let mut stage = stage("alpha beta\n  gamma = x;\n");

    let _session = begin(&mut stage);

    assert_eq!(stage.draw()[..2], ["aapha abta", "  acmma = ad"]);
}

#[test]
fn the_words_labelled_are_those_of_the_next_frame_and_not_of_the_last() {
    let lines: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut stage = stage(&lines);

    // The move scrolls the view, and no frame is drawn before the words are labelled.
    stage.act(|editor: &mut Editor, _| editor.goto_line(151, Movement::Move));
    let _session = begin(&mut stage);

    let rows = stage.draw();
    let text: Vec<&String> = rows.iter().filter(|row| !row.is_empty()).collect();
    assert!(text.len() > 3);
    for row in text {
        assert!(!row.starts_with("line "), "`line` is under a label: {row}");
        assert_eq!(&row[2..5], "ne ", "{row}");
    }
}

#[test]
fn typing_a_label_selects_its_word_and_draws_the_text_again() {
    let mut stage = stage("alpha beta gamma\n");

    jump(&mut stage, "ab", Movement::Move);

    assert_eq!(selection(&mut stage), (6, 10));
    assert_eq!(stage.draw()[0], "alpha beta gamma");
}

#[test]
fn the_first_key_leaves_only_the_labels_it_starts() {
    // Two more words than one first key can label, seven to a line.
    let words: Vec<String> = (0..ALPHABET.len() + 2).map(|i| format!("w{i:02}")).collect();
    let lines: Vec<String> = words.chunks(7).map(|line| line.join(" ")).collect();
    let mut stage = stage(&format!("{}\n", lines.join("\n")));
    let session = begin(&mut stage);

    let flow = press(&mut stage, &session, KeyCode::Char('b'), Movement::Move);

    assert_eq!(flow, ClaimFlow::Continue);
    let rows = stage.draw();
    assert_eq!(rows[..3], lines[..3], "the `a` labels are gone");
    assert_eq!(rows[3], "w21 w22 w23 w24 w25 ba6 bb7");
}

#[test]
fn a_key_that_is_no_label_ends_the_jump_where_the_selection_was() {
    for keys in
        [vec![KeyCode::Esc], vec![KeyCode::Char('z')], vec![KeyCode::Char('a'), KeyCode::Char('z')]]
    {
        let mut stage = stage("alpha beta gamma\n");
        let session = begin(&mut stage);

        let flows: Vec<ClaimFlow> =
            keys.iter().map(|&code| press(&mut stage, &session, code, Movement::Move)).collect();

        assert_eq!(flows.last(), Some(&ClaimFlow::Release), "{keys:?}");
        assert_eq!(selection(&mut stage), (0, 0), "{keys:?}");
        assert_eq!(stage.draw()[0], "alpha beta gamma", "{keys:?}");
    }
}

#[test]
fn a_label_key_held_with_a_modifier_ends_the_jump() {
    let mut stage = stage("alpha beta gamma\n");
    let session = begin(&mut stage);
    let chord = KeyChord { code: KeyCode::Char('a'), modifiers: KeyModifiers::CONTROL };

    let flow =
        stage.act(|editor: &mut Editor, ctx| session.key(editor, ctx, &chord, Movement::Move));

    assert_eq!(flow, ClaimFlow::Release);
    assert_eq!(stage.draw()[0], "alpha beta gamma");
}

#[test]
fn extending_takes_in_everything_from_the_selection_to_the_word() {
    let mut stage = stage("alpha beta gamma\n");
    select(&mut stage, 6, 10);

    // Nearest first from the end of `beta`: `gamma`, then `beta`, then `alpha`.
    jump(&mut stage, "aa", Movement::Extend);

    assert_eq!(selection(&mut stage), (6, 16));
}

#[test]
fn extending_to_a_word_before_the_selection_turns_it_around() {
    let mut stage = stage("alpha beta gamma\n");
    select(&mut stage, 6, 10);

    jump(&mut stage, "ac", Movement::Extend);

    assert_eq!(selection(&mut stage), (10, 0));
}

#[test]
fn the_labels_go_when_the_key_claim_is_dropped() {
    let mut stage = stage("alpha beta gamma\n");
    let session = begin(&mut stage);
    assert_eq!(stage.draw()[0], "aapha abta acmma");

    drop(session);

    assert_eq!(stage.draw()[0], "alpha beta gamma");
}

#[test]
fn an_edit_from_elsewhere_takes_the_labels_down_and_the_next_key_goes_nowhere() {
    let mut stage = stage("alpha beta gamma\n");
    let session = begin(&mut stage);

    insert(&stage, 0, "new ");
    stage.settle();

    assert_eq!(stage.draw()[0], "new alpha beta gamma");
    let before = selection(&mut stage);
    assert_eq!(press(&mut stage, &session, KeyCode::Char('a'), Movement::Move), ClaimFlow::Release);
    assert_eq!(selection(&mut stage), before);
}

#[test]
fn nothing_is_claimed_with_no_word_on_screen() {
    let mut stage = stage("  ;; ()\n");

    let session = stage.act(|editor: &mut Editor, ctx| {
        Session::begin(
            editor,
            ctx.area().expect("the editor is shown"),
            ctx.mode(),
            ctx.in_window(),
        )
    });

    assert!(session.is_none());
}

#[test]
fn a_jump_can_be_gone_back_from() {
    let mut stage = stage("alpha beta gamma\n");
    let shown = stage.buffer().id();

    jump(&mut stage, "ac", Movement::Move);

    let here = Location { buffer: shown, selection: Selection::single(11, 16) };
    let back = stage.handle(|ctx| keydo_jump_list::backward(ctx, here, 1));
    assert_eq!(back.map(|to| to.selection), Some(Selection::point(0)));
}

/// Inline text before one char, as an inlay hint is.
struct Hint(usize, &'static str);

/// Provides a [`Hint`] of `: u32` before char 5.
struct Hinted;

impl Plugin for Hinted {
    type Requires = ();

    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
        registrar.register_layout("hint", Hint(5, ": u32"));
        Ok(())
    }
}

impl LayoutProvider for Hint {
    fn layout(
        &self,
        _: Ctx<'_, Global>,
        _: DocumentView<'_>,
        _: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        sink.inline_text(self.0, self.1, ui::TEXT_MUTED);
    }
}

#[test]
fn a_label_is_not_split_around_inline_text() {
    let mut stage = stage("let x = total;\n");
    Plugged::new(Hinted, stage.env_mut());
    stage.draw();

    let _session = begin(&mut stage);

    assert_eq!(stage.draw()[0], "aat x: u32 = abtal;");
}
