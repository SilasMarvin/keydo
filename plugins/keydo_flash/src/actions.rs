//! The actions that label the words on screen, and the key claim that reads a label.

use std::sync::Arc;

use keydo_core::action::Action;
use keydo_core::action::ClaimFlow;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::extensions::Extensible;
use keydo_core::keymap::KeyChord;
use keydo_core::movement::Movement;
use keydo_core::plugin::deps::crossterm::event::KeyCode;
use keydo_core::register_widget_action_in;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::Labels;
use crate::Session;
use crate::labels::Target;

pub struct JumpToWord;

impl Action for JumpToWord {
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
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(label_words(editor, ctx, Movement::Move))
}

pub struct ExtendToWord;

impl Action for ExtendToWord {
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
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(label_words(editor, ctx, Movement::Extend))
}

/// Draws the labels and claims the keys that pick one; does nothing with no word on screen.
fn label_words(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    behaviour: Movement,
) -> WidgetActionOutcome<Editor> {
    let Some(area) = ctx.area() else { return WidgetActionOutcome::Done };
    let Some(session) = Session::begin(editor, area, ctx.mode(), ctx.in_window()) else {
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
        ctx: &mut CtxMut<'_, Of<Editor>>,
        chord: &KeyChord,
        behaviour: Movement,
    ) -> ClaimFlow {
        let flow = self.read(editor, ctx, chord, behaviour);
        if flow == ClaimFlow::Release {
            editor.document.extensions_mut().remove::<Labels>();
        }
        flow
    }

    fn read(
        &self,
        editor: &mut Editor,
        ctx: &mut CtxMut<'_, Of<Editor>>,
        chord: &KeyChord,
        behaviour: Movement,
    ) -> ClaimFlow {
        let KeyCode::Char(key) = chord.code else {
            return ClaimFlow::Release;
        };
        // The words are not where they were once the text has changed.
        let moved = editor.document.buffer.read().history.mutation_epoch() != self.epoch;
        if moved || !chord.modifiers.is_empty() {
            return ClaimFlow::Release;
        }
        let Some(&first) = self.first.get() else {
            if !self.targets.iter().any(|target| target.label[0] == key) {
                return ClaimFlow::Release;
            }
            // Only this claim sets it, and it gets here once.
            let _ = self.first.set(key);
            return ClaimFlow::Continue;
        };
        if let Some(target) = self.targets.iter().find(|target| target.label == [first, key]) {
            go_to(editor, ctx, target, behaviour);
        }
        ClaimFlow::Release
    }
}

/// Selects the word, or extends the primary selection to take it in, recording the jump.
fn go_to(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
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
    keydo_jump_list::jump(&mut ctx.in_window_mut(), editor, |editor| {
        editor.set_selection(selection)
    });
}
