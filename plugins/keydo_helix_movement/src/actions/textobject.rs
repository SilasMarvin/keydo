//! Text object selection (`m i` and `m a`).
//!
//! The key after them names the object: a letter in `objects`, or any character but an ASCII
//! letter or digit for the pair of delimiters it belongs to. Any other key cancels. The object
//! replaces the selection in select mode too, as in helix.

use keydo_core::action::Action;
use keydo_core::action::KeyChoices;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::Movement;
use keydo_core::movement::pair::Pair;
use keydo_core::register_action;
use keydo_core::syntax::textobject::SyntaxObject;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::goto_object::report_unmarked;
use super::list_delimiters;
use crate::last_motion::make_motion;
use crate::textobject::Extent;
use crate::textobject::TextObject;
use crate::textobject::select_textobject;

/// Select inside the text object the next key names.
pub struct SelectInsideTextObject;

impl Action for SelectInsideTextObject {
    const ID: &'static str = "keydo_helix_movement.select_inside_text_object";
    const TITLE: &'static str = "Select Inside Text Object";
    const DESCRIPTION: &'static str = "Select inside the object the next key names: w word, \
        W WORD, p paragraph, f function, t type, a parameter or argument, c comment, T test, e entry, \
        x XML element, m closest pair, or a delimiter such as ( or \".";
    const CATEGORY: &'static str = "Selection";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SelectInsideTextObject, in *, select_inside);

fn select_inside(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(select_object(Extent::Inside))
}

/// Select around the text object the next key names.
pub struct SelectAroundTextObject;

impl Action for SelectAroundTextObject {
    const ID: &'static str = "keydo_helix_movement.select_around_text_object";
    const TITLE: &'static str = "Select Around Text Object";
    const DESCRIPTION: &'static str = "Select the object the next key names with its surrounding \
        space or delimiters: w word, W WORD, p paragraph, f function, t type, a parameter or argument, \
        c comment, T test, e entry, x XML element, m closest pair, or a delimiter such as ( or \".";
    const CATEGORY: &'static str = "Selection";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SelectAroundTextObject, in *, select_around);

fn select_around(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(select_object(Extent::Around))
}

fn select_object(extent: Extent) -> WidgetActionOutcome<Editor> {
    WidgetActionOutcome::choose_key(objects(), move |editor: &mut Editor, object, ctx| {
        let count = count(ctx.read_only()).into();
        make_motion(editor, ctx, Movement::Move, move |editor, _behaviour, ctx| {
            let selected = {
                let buffer = editor.document().buffer().read();
                let (text, syntax) = (buffer.rope().slice(..), buffer.syntax());
                let selection = editor.document().selection().clone();
                let languages = ctx.runtime().languages();
                select_textobject(text, syntax, languages, selection, object, extent, count)
            };
            if let Some(selected) = selected {
                editor.set_selection(selected);
            } else if let TextObject::Syntax(object) = object {
                let part = if extent == Extent::Inside { "the inside of " } else { "" };
                report_unmarked(editor, part, object, ctx);
            }
        });
        Ok(WidgetActionOutcome::done())
    })
}

fn objects() -> KeyChoices<TextObject> {
    let pair_of = |delimiter| TextObject::Pair(Pair::Of(delimiter));
    let named = KeyChoices::new()
        .key('w', "Word", TextObject::Word)
        .key('W', "Long Word", TextObject::LongWord)
        .key('p', "Paragraph", TextObject::Paragraph)
        .key('f', "Function", TextObject::Syntax(SyntaxObject::Function))
        .key('t', "Type", TextObject::Syntax(SyntaxObject::Type))
        .key('a', "Parameter", TextObject::Syntax(SyntaxObject::Parameter))
        .key('c', "Comment", TextObject::Syntax(SyntaxObject::Comment))
        .key('T', "Test", TextObject::Syntax(SyntaxObject::Test))
        .key('e', "Entry", TextObject::Syntax(SyntaxObject::Entry))
        .key('x', "Element", TextObject::Syntax(SyntaxObject::Element))
        .key('m', "Closest Pair", TextObject::Pair(Pair::Closest));
    // Unassigned letters and digits stay free for objects to come.
    list_delimiters(named, pair_of)
        .or_char("Other Delimiter", move |ch| (!ch.is_ascii_alphanumeric()).then(|| pair_of(ch)))
}
