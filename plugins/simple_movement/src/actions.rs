use clap::Parser;
use keydo_core::{
    action::{KeydoAction, ParsedActionParams, WidgetActionIn, WidgetTarget},
    plugin::PluginResult,
    transaction::Transaction,
    tui::widget::{
        WidgetInputContext, WidgetId,
        editor::{Editor, apply_transaction},
    },
};

use crate::{EditorNormal, utils::move_vert};

pub struct MoveLineDown;

#[derive(Parser, Debug, Clone)]
#[command(no_binary_name = true)]
pub struct MoveLineDownPayload {
    #[arg(
        long,
        short = 'c',
        value_name = "COUNT",
        default_value_t = 1,
        help = "Number of lines to move the cursor down."
    )]
    pub count: u16,
}

impl KeydoAction for MoveLineDown {
    const ID: &'static str = "simple_movement.move_line_down";
    const TITLE: &'static str = "Move Line Down";
    const DESCRIPTION: &'static str = "Move the cursor down by the given line count.";
    const CATEGORY: &'static str = "Movement";
    type Params = ParsedActionParams<MoveLineDownPayload>;
    type Target = WidgetTarget<Editor>;
}

impl WidgetActionIn<EditorNormal> for MoveLineDown {}

pub fn move_line_down(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<MoveLineDownPayload>,
    _ctx: &mut WidgetInputContext<'_>,
) -> PluginResult {
    let mut buffer_guard = editor.buffer.write();
    let rope = &buffer_guard.rope;
    let doc = rope.slice(..);

    let cursor = editor.selection.primary().cursor(doc);
    let delta = payload.params.count.max(1) as isize;
    let selection = move_vert(doc, cursor, delta);
    let transaction = Transaction::new_from_slice(doc).with_selection(selection);

    apply_transaction(&mut buffer_guard.rope, &mut editor.selection, transaction);

    Ok(())
}
