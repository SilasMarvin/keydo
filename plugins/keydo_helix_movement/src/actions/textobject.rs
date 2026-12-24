//! Text object selection (`m i` and `m a`) on the keystream-claim mechanism.
//!
//! Each action claims the next key, which names the object: a letter in `object_named`, or any
//! character but an ASCII letter or digit for the pair of delimiters it belongs to. Any other key
//! cancels. The object replaces the selection in select mode too, as in helix.

use keydo_core::action::Action;
use keydo_core::action::ClaimFlow;
use keydo_core::action::KeyList;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::pair::Pair;
use keydo_core::movement::textobject::Extent;
use keydo_core::movement::textobject::TextObject;
use keydo_core::register_action;
use keydo_core::syntax::textobject::SyntaxObject;
use keydo_core::tui::widget::editor::Editor;

use super::DELIMITERS;
use super::count;
use super::goto_object::report_unmarked;
use super::typed_char;

/// Select inside the text object the next key names.
pub struct SelectTextObjectInside;

impl Action for SelectTextObjectInside {
    const ID: &'static str = "keydo_helix_movement.select_textobject_inside";
    const TITLE: &'static str = "Select Inside Text Object";
    const DESCRIPTION: &'static str = "Select inside the object the next key names: w word, \
        W WORD, p paragraph, f function, t type, a parameter or argument, c comment, T test, e entry, \
        x XML element, m closest pair, or a delimiter such as ( or \".";
    const CATEGORY: &'static str = "Selection";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SelectTextObjectInside, in *, select_inside);

fn select_inside(
    _editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(claim_object(Extent::Inside, count(ctx.read_only())))
}

/// Select around the text object the next key names.
pub struct SelectTextObjectAround;

impl Action for SelectTextObjectAround {
    const ID: &'static str = "keydo_helix_movement.select_textobject_around";
    const TITLE: &'static str = "Select Around Text Object";
    const DESCRIPTION: &'static str = "Select the object the next key names with its surrounding \
        space or delimiters: w word, W WORD, p paragraph, f function, t type, a parameter or argument, \
        c comment, T test, e entry, x XML element, m closest pair, or a delimiter such as ( or \".";
    const CATEGORY: &'static str = "Selection";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SelectTextObjectAround, in *, select_around);

fn select_around(
    _editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(claim_object(Extent::Around, count(ctx.read_only())))
}

/// The objects [`object_named`] knows by a letter.
const OBJECTS: [(&str, &str); 11] = [
    ("w", "Word"),
    ("W", "Long Word"),
    ("p", "Paragraph"),
    ("f", "Function"),
    ("t", "Type"),
    ("a", "Parameter"),
    ("c", "Comment"),
    ("T", "Test"),
    ("e", "Entry"),
    ("x", "Element"),
    ("m", "Closest Pair"),
];

fn claim_object(extent: Extent, count: u16) -> WidgetActionOutcome<Editor> {
    let keys = KeyList::new(OBJECTS.into_iter().chain(DELIMITERS));
    WidgetActionOutcome::claim_listing(keys, move |editor: &mut Editor, chord, ctx| {
        let Some(object) = typed_char(chord).and_then(object_named) else {
            return ClaimFlow::Release;
        };
        let is_marked = editor.select_textobject(object, extent, count, ctx.runtime());
        if let (false, TextObject::Syntax(object)) = (is_marked, object) {
            let part = if extent == Extent::Inside { "the inside of " } else { "" };
            report_unmarked(editor, part, object, ctx);
        }
        ClaimFlow::Release
    })
}

fn object_named(ch: char) -> Option<TextObject> {
    match ch {
        'w' => Some(TextObject::Word),
        'W' => Some(TextObject::LongWord),
        'p' => Some(TextObject::Paragraph),
        'm' => Some(TextObject::Pair(Pair::Closest)),
        'f' => Some(TextObject::Syntax(SyntaxObject::Function)),
        't' => Some(TextObject::Syntax(SyntaxObject::Type)),
        'a' => Some(TextObject::Syntax(SyntaxObject::Parameter)),
        'c' => Some(TextObject::Syntax(SyntaxObject::Comment)),
        'T' => Some(TextObject::Syntax(SyntaxObject::Test)),
        'e' => Some(TextObject::Syntax(SyntaxObject::Entry)),
        'x' => Some(TextObject::Syntax(SyntaxObject::Element)),
        // Unassigned letters and digits stay free for objects to come.
        ch if ch.is_ascii_alphanumeric() => None,
        ch => Some(TextObject::Pair(Pair::Of(ch))),
    }
}

#[cfg(test)]
mod tests;
