//! The actions that label the words on screen and go to the one whose label is typed.

use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Movement;
use keydo_core::register_action;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;

use crate::Session;
use crate::labels::Target;

pub struct JumpToWord;

impl Action for JumpToWord {
    const ID: &'static str = "keydo_flash.jump_to_word";
    const TITLE: &'static str = "Jump to Word";
    const DESCRIPTION: &'static str =
        "Label every word on screen and select the one whose label is typed.";
    const CATEGORY: &'static str = "Movement";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(JumpToWord, in *, jump_to_word);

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
    const TITLE: &'static str = "Extend to Word";
    const DESCRIPTION: &'static str =
        "Label every word on screen and extend the selection to the one whose label is typed.";
    const CATEGORY: &'static str = "Movement";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(ExtendToWord, in *, extend_to_word);

fn extend_to_word(
    editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(label_words(editor, ctx, Movement::Extend))
}

/// Draws the labels and waits for one to be typed; does nothing with no word on screen.
fn label_words(
    editor: &mut Editor,
    ctx: &mut CtxMut<'_, Of<Editor>>,
    behaviour: Movement,
) -> WidgetActionOutcome<Editor> {
    let Some(area) = ctx.area() else { return WidgetActionOutcome::done() };
    let Some(session) = Session::begin(editor, area, ctx.mode(), ctx.in_window()) else {
        return WidgetActionOutcome::done();
    };
    WidgetActionOutcome::read_char(move |editor: &mut Editor, first, _| {
        if !session.fits(editor) || !session.start(first) {
            return Ok(WidgetActionOutcome::done());
        }
        Ok(WidgetActionOutcome::read_char(move |editor: &mut Editor, second, ctx| {
            if session.fits(editor)
                && let Some(target) = session.live().find(|target| target.label[1] == second)
            {
                go_to(editor, ctx, target, behaviour);
            }
            Ok(WidgetActionOutcome::done())
        }))
    })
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
            let primary = editor.document().selection().primary();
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
