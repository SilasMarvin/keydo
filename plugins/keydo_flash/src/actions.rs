//! The actions that label the words on screen, and the key claim that reads a label.

use std::sync::Arc;

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::extensions::Extensible;
use keydo_core::keymap::KeyChord;
use keydo_core::movement::Movement;
use keydo_core::plugin::deps::crossterm::event::KeyCode;
use keydo_core::register_widget_action_in;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use crate::Labels;
use crate::Session;
use crate::labels::Target;

pub struct JumpToWord;

impl KeydoAction for JumpToWord {
    const ID: &'static str = "keydo_flash.jump_to_word";
    const TITLE: &'static str = "Jump To Word";
    const DESCRIPTION: &'static str =
        "Label every word on screen and select the one whose label is typed.";
    const CATEGORY: &'static str = "Movement";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(JumpToWord, *, jump_to_word);

fn jump_to_word(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _params: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    Ok(label_words(editor, ctx, Movement::Move))
}

pub struct ExtendToWord;

impl KeydoAction for ExtendToWord {
    const ID: &'static str = "keydo_flash.extend_to_word";
    const TITLE: &'static str = "Extend To Word";
    const DESCRIPTION: &'static str =
        "Label every word on screen and extend the selection to the one whose label is typed.";
    const CATEGORY: &'static str = "Movement";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(ExtendToWord, *, extend_to_word);

fn extend_to_word(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _params: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    Ok(label_words(editor, ctx, Movement::Extend))
}

/// Draws the labels and claims the keys that pick one; does nothing with no word on screen.
fn label_words(
    editor: &mut Editor,
    ctx: &mut dyn ExecutionContext,
    behaviour: Movement,
) -> WidgetActionOutcome<Editor> {
    let (mode, shown) = (ctx.mode(), ctx.area().zip(ctx.view()));
    let Some(session) = shown.and_then(|(area, view)| Session::begin(editor, area, mode, &view))
    else {
        return WidgetActionOutcome::Done;
    };
    WidgetActionOutcome::claim(move |editor, ctx, chord| {
        session.key(editor, ctx, &chord, behaviour)
    })
}

impl Session {
    /// Takes one key of a label: the first narrows the labels to those it starts, the second
    /// goes to the word it names. Any other key ends the jump where the selection is.
    pub(crate) fn key(
        self: &Arc<Self>,
        editor: &mut Editor,
        ctx: &mut dyn ExecutionContext,
        chord: &KeyChord,
        behaviour: Movement,
    ) -> Flow {
        let flow = self.read(editor, ctx, chord, behaviour);
        if flow == Flow::Done {
            editor.document.extensions_mut().remove::<Labels>();
        }
        flow
    }

    fn read(
        &self,
        editor: &mut Editor,
        ctx: &mut dyn ExecutionContext,
        chord: &KeyChord,
        behaviour: Movement,
    ) -> Flow {
        let KeyCode::Char(key) = chord.code else {
            return Flow::Done;
        };
        // The words are not where they were once the text has changed.
        let moved = editor.document.buffer.read().history.mutation_epoch() != self.epoch;
        if moved || !chord.modifiers.is_empty() {
            return Flow::Done;
        }
        let Some(&first) = self.first.get() else {
            if !self.targets.iter().any(|target| target.label[0] == key) {
                return Flow::Done;
            }
            // Only this claim sets it, and it gets here once.
            let _ = self.first.set(key);
            return Flow::Continue;
        };
        if let Some(target) = self.targets.iter().find(|target| target.label == [first, key]) {
            go_to(editor, ctx, target, behaviour);
        }
        Flow::Done
    }
}

/// Selects the word, or extends the primary selection to take it in, recording the jump.
fn go_to(
    editor: &mut Editor,
    ctx: &mut dyn ExecutionContext,
    target: &Target,
    behaviour: Movement,
) {
    let word = &target.word;
    let selection = match behaviour {
        Movement::Move => Selection::single(word.start, word.end),
        Movement::Extend => {
            let primary = editor.document.selection().primary();
            if word.start >= primary.from() {
                Selection::single(primary.from(), word.end)
            } else {
                Selection::single(primary.to(), word.start)
            }
        }
    };
    keydo_jump_list::jump(ctx, editor, |editor| editor.set_selection(selection));
}
