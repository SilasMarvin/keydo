//! Adding, replacing and deleting the delimiters around a selection (`m s`, `m r` and `m d`) on the
//! keystream-claim mechanism.
//!
//! Each action claims the keys that name the delimiters: either side of a bracket for both, any
//! other character for itself, or `m` for the closest pair when replacing or deleting. Any other
//! key cancels.

use keydo_core::action::Action;
use keydo_core::action::ClaimFlow;
use keydo_core::action::KeyList;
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

use super::DELIMITERS;
use super::count;
use super::modes::exit_select_mode_if_active;
use super::typed_char;

/// Surround each selection with the delimiters the next key names, or with line breaks for Enter.
pub struct SurroundAdd;

impl Action for SurroundAdd {
    const ID: &'static str = "keydo_helix_movement.surround_add";
    const TITLE: &'static str = "Surround Selection";
    const DESCRIPTION: &'static str = "Put the delimiters the next key names around each \
        selection: a bracket for its pair, Enter for line breaks, or any other character twice.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SurroundAdd, in *, surround_add);

fn surround_add(
    _editor: &mut Editor,
    _params: &(),
    _ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let keys = KeyList::new(DELIMITERS.into_iter().chain([("Enter", "Line Breaks")]));
    Ok(WidgetActionOutcome::claim_listing(keys, |editor: &mut Editor, chord, ctx| {
        let (open, close) = if chord.code == KeyCode::Enter && chord.modifiers.is_empty() {
            let line_ending = editor.document().buffer().read().line_ending().as_str();
            (line_ending.to_string(), line_ending.to_string())
        } else if let Some(ch) = typed_char(chord) {
            let (open, close) = delimiters(ch);
            (open.to_string(), close.to_string())
        } else {
            return ClaimFlow::Release;
        };
        if editor.surround_add(&open, &close, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
        ClaimFlow::Release
    }))
}

/// Replace the pair the next key names with the one the key after it names.
pub struct SurroundReplace;

impl Action for SurroundReplace {
    const ID: &'static str = "keydo_helix_movement.surround_replace";
    const TITLE: &'static str = "Replace Surrounding Pair";
    const DESCRIPTION: &'static str = "Replace the delimiters the next key names, or m for the \
        closest, with those the key after it names. A count picks a pair further out.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SurroundReplace, in *, surround_replace);

fn surround_replace(
    _editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let count = count(ctx.read_only());
    let mut replaced = None;
    Ok(WidgetActionOutcome::claim_listing(pairs(), move |editor: &mut Editor, chord, ctx| {
        let Some(ch) = typed_char(chord) else { return ClaimFlow::Release };
        let Some(pair) = replaced else {
            let pair = pair_named(ch);
            replaced = Some(pair);
            // With nothing to replace, the next key is a command again.
            let found = has_pair(editor, pair, count, ctx);
            return if found {
                ClaimFlow::ContinueListing(KeyList::new(DELIMITERS))
            } else {
                ClaimFlow::Release
            };
        };
        let (open, close) = delimiters(ch);
        let (open, close) = (open.to_string(), close.to_string());
        if editor.surround_replace(pair, count, &open, &close, ctx.runtime()) {
            exit_select_mode_if_active(ctx);
        }
        ClaimFlow::Release
    }))
}

/// Delete the pair the next key names.
pub struct SurroundDelete;

impl Action for SurroundDelete {
    const ID: &'static str = "keydo_helix_movement.surround_delete";
    const TITLE: &'static str = "Delete Surrounding Pair";
    const DESCRIPTION: &'static str = "Delete the delimiters the next key names, or m for the \
        closest, from around each selection. A count picks a pair further out.";
    const CATEGORY: &'static str = "Editing";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(SurroundDelete, in *, surround_delete);

fn surround_delete(
    _editor: &mut Editor,
    _params: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    let count = count(ctx.read_only());
    Ok(WidgetActionOutcome::claim_listing(pairs(), move |editor: &mut Editor, chord, ctx| {
        if let Some(pair) = typed_char(chord).map(pair_named)
            && has_pair(editor, pair, count, ctx)
            && editor.surround_delete(pair, count, ctx.runtime())
        {
            exit_select_mode_if_active(ctx);
        }
        ClaimFlow::Release
    }))
}

/// The keys for [`pair_named`].
fn pairs() -> KeyList {
    KeyList::new([("m", "Closest Pair")].into_iter().chain(DELIMITERS))
}

fn pair_named(ch: char) -> Pair {
    if ch == 'm' { Pair::Closest } else { Pair::Of(ch) }
}

/// Whether any selection has the pair, telling the user when some or all do not.
fn has_pair(editor: &Editor, pair: Pair, count: u16, ctx: &mut CtxMut<'_, Of<Editor>>) -> bool {
    let found = editor.surrounded_ranges(pair, count);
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
