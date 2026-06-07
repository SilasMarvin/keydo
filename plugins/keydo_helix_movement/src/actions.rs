//! Widget actions for helix-style movement.
//!
//! Every action targets the editor widget and is registered for all editor
//! modes (the mode-gating happens in the keymap layer), so users can rebind
//! any of them in whichever mode they like.

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::graphemes::prev_grapheme_boundary;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::movement::Movement;
use keydo_core::plugin::PluginResult;
use keydo_core::register_widget_action_in;
use keydo_core::selection::Range;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowOps;

use crate::EditorInsert;
use crate::EditorNormal;

/// Define a unit-payload editor action and register it for all editor modes.
macro_rules! editor_action {
    ($action:ident, $id:literal, $title:literal, $desc:literal, $category:literal, $handler:path) => {
        pub struct $action;

        impl KeydoAction for $action {
            const ID: &'static str = $id;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $desc;
            const CATEGORY: &'static str = $category;
            type Params = ();
            type Target = WidgetTarget<Editor>;
        }

        register_widget_action_in!($action, *, $handler);
    };
}

//////////////////////////////////////////////////////////
// Movement
//////////////////////////////////////////////////////////

editor_action!(
    MoveCharLeft,
    "keydo_helix_movement.move_char_left",
    "Move Character Left",
    "Move the cursor left by one character.",
    "Movement",
    move_char_left
);

fn move_char_left(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_char_left(1, Movement::Move);
    Ok(())
}

editor_action!(
    MoveCharRight,
    "keydo_helix_movement.move_char_right",
    "Move Character Right",
    "Move the cursor right by one character.",
    "Movement",
    move_char_right
);

fn move_char_right(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_char_right(1, Movement::Move);
    Ok(())
}

editor_action!(
    MoveLineUp,
    "keydo_helix_movement.move_line_up",
    "Move Line Up",
    "Move the cursor up by one line.",
    "Movement",
    move_line_up
);

fn move_line_up(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_line_up(1, Movement::Move);
    Ok(())
}

editor_action!(
    MoveLineDown,
    "keydo_helix_movement.move_line_down",
    "Move Line Down",
    "Move the cursor down by one line.",
    "Movement",
    move_line_down
);

fn move_line_down(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_line_down(1, Movement::Move);
    Ok(())
}

editor_action!(
    MoveNextWordStart,
    "keydo_helix_movement.move_next_word_start",
    "Move Next Word Start",
    "Select up to the start of the next word.",
    "Movement",
    move_next_word_start
);

fn move_next_word_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_next_word_start(1);
    Ok(())
}

editor_action!(
    MovePrevWordStart,
    "keydo_helix_movement.move_prev_word_start",
    "Move Previous Word Start",
    "Select back to the start of the previous word.",
    "Movement",
    move_prev_word_start
);

fn move_prev_word_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_prev_word_start(1);
    Ok(())
}

editor_action!(
    MoveNextWordEnd,
    "keydo_helix_movement.move_next_word_end",
    "Move Next Word End",
    "Select up to the end of the next word.",
    "Movement",
    move_next_word_end
);

fn move_next_word_end(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_next_word_end(1);
    Ok(())
}

editor_action!(
    MoveNextLongWordStart,
    "keydo_helix_movement.move_next_long_word_start",
    "Move Next Long Word Start",
    "Select up to the start of the next whitespace-delimited word.",
    "Movement",
    move_next_long_word_start
);

fn move_next_long_word_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_next_long_word_start(1);
    Ok(())
}

editor_action!(
    MovePrevLongWordStart,
    "keydo_helix_movement.move_prev_long_word_start",
    "Move Previous Long Word Start",
    "Select back to the start of the previous whitespace-delimited word.",
    "Movement",
    move_prev_long_word_start
);

fn move_prev_long_word_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_prev_long_word_start(1);
    Ok(())
}

editor_action!(
    MoveNextLongWordEnd,
    "keydo_helix_movement.move_next_long_word_end",
    "Move Next Long Word End",
    "Select up to the end of the next whitespace-delimited word.",
    "Movement",
    move_next_long_word_end
);

fn move_next_long_word_end(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_next_long_word_end(1);
    Ok(())
}

editor_action!(
    MoveLineStart,
    "keydo_helix_movement.move_line_start",
    "Move to Line Start",
    "Move the cursor to the first column of the line.",
    "Movement",
    move_line_start
);

fn move_line_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_line_start(Movement::Move);
    Ok(())
}

editor_action!(
    MoveLineEnd,
    "keydo_helix_movement.move_line_end",
    "Move to Line End",
    "Move the cursor to the last character of the line.",
    "Movement",
    move_line_end
);

fn move_line_end(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_line_end(Movement::Move);
    Ok(())
}

editor_action!(
    MoveFirstNonWhitespace,
    "keydo_helix_movement.move_first_nonwhitespace",
    "Move to First Non-Whitespace",
    "Move the cursor to the first non-whitespace character of the line.",
    "Movement",
    move_first_nonwhitespace
);

fn move_first_nonwhitespace(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_first_nonwhitespace(Movement::Move);
    Ok(())
}

editor_action!(
    GotoFileStart,
    "keydo_helix_movement.goto_file_start",
    "Go to File Start",
    "Move the cursor to the beginning of the file.",
    "Movement",
    goto_file_start
);

fn goto_file_start(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.goto_file_start(Movement::Move);
    Ok(())
}

editor_action!(
    GotoFileEnd,
    "keydo_helix_movement.goto_file_end",
    "Go to Last Line",
    "Move the cursor to the last line of the file.",
    "Movement",
    goto_file_end
);

fn goto_file_end(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.goto_last_line(Movement::Move);
    Ok(())
}

editor_action!(
    HalfPageUp,
    "keydo_helix_movement.half_page_up",
    "Half Page Up",
    "Move the cursor up by half of the viewport height.",
    "Movement",
    half_page_up
);

fn half_page_up(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_half_page_up(Movement::Move);
    Ok(())
}

editor_action!(
    HalfPageDown,
    "keydo_helix_movement.half_page_down",
    "Half Page Down",
    "Move the cursor down by half of the viewport height.",
    "Movement",
    half_page_down
);

fn half_page_down(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.move_half_page_down(Movement::Move);
    Ok(())
}

//////////////////////////////////////////////////////////
// Selection manipulation
//////////////////////////////////////////////////////////

editor_action!(
    ExtendLineBelow,
    "keydo_helix_movement.extend_line_below",
    "Extend Line Below",
    "Select the current line; repeat to extend one line down.",
    "Selection",
    extend_line_below
);

fn extend_line_below(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.extend_line_below();
    Ok(())
}

editor_action!(
    CollapseSelection,
    "keydo_helix_movement.collapse_selection",
    "Collapse Selection",
    "Collapse every selection to a cursor.",
    "Selection",
    collapse_selection
);

fn collapse_selection(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.collapse_selection();
    Ok(())
}

//////////////////////////////////////////////////////////
// Edits
//////////////////////////////////////////////////////////

editor_action!(
    DeleteSelection,
    "keydo_helix_movement.delete_selection",
    "Delete Selection",
    "Delete the selected text.",
    "Editing",
    delete_selection
);

fn delete_selection(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.delete_selection(ctx.runtime());
    Ok(())
}

//////////////////////////////////////////////////////////
// Mode changes
//////////////////////////////////////////////////////////

/// Set the focused editor widget's mode.
fn set_editor_mode(ctx: &mut InputContext<'_>, mode: ModeId) -> PluginResult {
    let Some(active) = ctx.window().focused_widget().typed::<Editor>() else {
        return Ok(());
    };
    ctx.window().set_mode(active.handle, mode)?;
    Ok(())
}

editor_action!(
    InsertBefore,
    "keydo_helix_movement.insert_before",
    "Insert Before",
    "Enter insert mode before the selection.",
    "Modes",
    insert_before
);

fn insert_before(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.document.selection =
        editor.document.selection.clone().transform(|range| Range::point(range.from()));
    set_editor_mode(ctx, EditorInsert::ID.into())
}

editor_action!(
    InsertAfter,
    "keydo_helix_movement.insert_after",
    "Insert After",
    "Enter insert mode after the selection.",
    "Modes",
    insert_after
);

fn insert_after(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    let selection = {
        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        editor.document.selection.clone().transform(|range| {
            // For a bare cursor, "after" means past the grapheme under it.
            let pos = if range.is_empty() {
                next_grapheme_boundary(slice, range.from())
            } else {
                range.to()
            };
            Range::point(pos)
        })
    };
    editor.document.selection = selection;
    set_editor_mode(ctx, EditorInsert::ID.into())
}

editor_action!(
    OpenBelow,
    "keydo_helix_movement.open_below",
    "Open Line Below",
    "Insert a new line below the cursor and enter insert mode.",
    "Modes",
    open_below
);

fn open_below(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.open_line_below(ctx.runtime());
    set_editor_mode(ctx, EditorInsert::ID.into())
}

editor_action!(
    OpenAbove,
    "keydo_helix_movement.open_above",
    "Open Line Above",
    "Insert a new line above the cursor and enter insert mode.",
    "Modes",
    open_above
);

fn open_above(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    editor.open_line_above(ctx.runtime());
    set_editor_mode(ctx, EditorInsert::ID.into())
}

editor_action!(
    ExitInsertMode,
    "keydo_helix_movement.exit_insert_mode",
    "Exit Insert Mode",
    "Return to normal mode.",
    "Modes",
    exit_insert_mode
);

fn exit_insert_mode(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut InputContext<'_>,
) -> PluginResult {
    // Like helix, leaving insert mode moves the cursor one grapheme left,
    // without crossing the start of the line.
    let selection = {
        let buffer_guard = editor.document.buffer.read();
        let slice = buffer_guard.rope.slice(..);
        editor.document.selection.clone().transform(|range| {
            let pos = range.cursor(slice);
            let line_start = slice.line_to_char(slice.char_to_line(pos));
            Range::point(prev_grapheme_boundary(slice, pos).max(line_start))
        })
    };
    editor.document.selection = selection;
    set_editor_mode(ctx, EditorNormal::ID.into())
}
