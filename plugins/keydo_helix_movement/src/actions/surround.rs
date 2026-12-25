//! Adding, replacing and deleting the delimiters around a selection (`m s`, `m r` and `m d`).
//!
//! Each action waits for the keys that name the delimiters: either side of a bracket for both, any
//! other character for itself, or `m` for the closest pair when replacing or deleting. Any other
//! key cancels.

use keydo_core::action::Action;
use keydo_core::action::KeyChoices;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Of;
use keydo_core::movement::pair::Pair;
use keydo_core::movement::pair::delimiters;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::register_action;
use keydo_core::term::KeyCode;
use keydo_core::tui::widget::editor::Editor;

use super::count;
use super::list_delimiters;
use super::modes::exit_select_mode_if_active;
use crate::surround;

/// Surround each selection with the delimiters the next key names, or with line breaks for Enter.
pub struct SurroundSelection;

impl Action for SurroundSelection {
    const ID: &'static str = "keydo_helix_movement.surround_selection";
    const TITLE: &'static str = "Surround Selection";
    const DESCRIPTION: &'static str = "Put the delimiters the next key names around each \
        selection: a bracket for its pair, Enter for line breaks, or any other character twice.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SurroundSelection, in *, surround_add);

fn surround_add(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let added = list_delimiters(KeyChoices::new(), Added::Delimiters)
        .key(KeyCode::Enter, "Line Breaks", Added::LineBreaks)
        .or_char("Other Character", |ch| Some(Added::Delimiters(ch)));
    Ok(WidgetActionOutcome::choose_key(added, |editor: &mut Editor, added, ctx| {
        let (open, close) = match added {
            Added::LineBreaks => {
                let line_ending = editor.document().buffer().read().line_ending().as_str();
                (line_ending.to_string(), line_ending.to_string())
            }
            Added::Delimiters(ch) => {
                let (open, close) = delimiters(ch);
                (open.to_string(), close.to_string())
            }
        };
        if surround::add(editor, &open, &close, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
        Ok(WidgetActionOutcome::done())
    }))
}

/// What goes around a selection.
enum Added {
    LineBreaks,
    /// The pair this character belongs to, or the character twice.
    Delimiters(char),
}

/// Replace the pair the next key names with the one the key after it names.
pub struct ReplaceSurroundingPair;

impl Action for ReplaceSurroundingPair {
    const ID: &'static str = "keydo_helix_movement.replace_surrounding_pair";
    const TITLE: &'static str = "Replace Surrounding Pair";
    const DESCRIPTION: &'static str = "Replace the delimiters the next key names, or m for the \
        closest, with those the key after it names. A count picks a pair further out.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(ReplaceSurroundingPair, in *, surround_replace);

fn surround_replace(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(WidgetActionOutcome::choose_key(pairs(), |editor: &mut Editor, pair, ctx| {
        let count = count(ctx.read_only()).into();
        // With nothing to replace, the next key is a command again.
        if !has_pair(editor, pair, count, ctx) {
            return Ok(WidgetActionOutcome::done());
        }
        let new = list_delimiters(KeyChoices::new(), delimiters)
            .or_char("Other Character", |ch| Some(delimiters(ch)));
        Ok(WidgetActionOutcome::choose_key(new, move |editor: &mut Editor, (open, close), ctx| {
            let (open, close) = (open.to_string(), close.to_string());
            if surround::replace(editor, pair, count, &open, &close, ctx.runtime()) {
                exit_select_mode_if_active(ctx);
            }
            Ok(WidgetActionOutcome::done())
        }))
    }))
}

/// Delete the pair the next key names.
pub struct DeleteSurroundingPair;

impl Action for DeleteSurroundingPair {
    const ID: &'static str = "keydo_helix_movement.delete_surrounding_pair";
    const TITLE: &'static str = "Delete Surrounding Pair";
    const DESCRIPTION: &'static str = "Delete the delimiters the next key names, or m for the \
        closest, from around each selection. A count picks a pair further out.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(DeleteSurroundingPair, in *, surround_delete);

fn surround_delete(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    Ok(WidgetActionOutcome::choose_key(pairs(), |editor: &mut Editor, pair, ctx| {
        let count = count(ctx.read_only()).into();
        if has_pair(editor, pair, count, ctx)
            && surround::delete(editor, pair, count, ctx.runtime())
        {
            exit_select_mode_if_active(ctx);
        }
        Ok(WidgetActionOutcome::done())
    }))
}

/// The pairs around a selection to replace or delete.
fn pairs() -> KeyChoices<Pair> {
    let closest = KeyChoices::new().key('m', "Closest Pair", Pair::Closest);
    list_delimiters(closest, Pair::Of).or_char("Other Character", |ch| Some(Pair::Of(ch)))
}

/// Whether any selection has the pair, telling the user when some or all do not.
fn has_pair(editor: &Editor, pair: Pair, count: usize, ctx: &mut CtxMut<'_, Of<Editor>>) -> bool {
    let found = surround::count_surrounded(editor, pair, count);
    let selections = editor.document().selection().len();
    if found < selections {
        let message = if found == 0 {
            "No surrounding pair found".to_string()
        } else {
            format!(
                "No surrounding pair found for {} of {selections} selections",
                selections - found
            )
        };
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(message));
    }
    found > 0
}
