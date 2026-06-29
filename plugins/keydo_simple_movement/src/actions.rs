use clap::Parser;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::movement::vertical::VerticalMode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;
use serde::Deserialize;
use serde::Serialize;

use crate::EditorNormal;

pub struct MoveLineDown;

#[derive(Parser, Debug, Clone, Serialize, Deserialize)]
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
    const ID: &'static str = "keydo_simple_movement.move_line_down";
    const TITLE: &'static str = "Move Line Down";
    const DESCRIPTION: &'static str = "Move the cursor down by the given line count.";
    const CATEGORY: &'static str = "Movement";
    type Params = ParsedActionParams<MoveLineDownPayload>;
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(MoveLineDown, EditorNormal, move_line_down);

pub fn move_line_down(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<MoveLineDownPayload>,
    ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    editor.move_vertical(
        payload.params.count,
        Direction::Forward,
        VerticalMode::Textual,
        Movement::Move,
        &ctx.config().editor,
    );
    Ok(WidgetActionOutcome::Done)
}

pub struct MoveLineUp;

#[derive(Parser, Debug, Clone, Serialize, Deserialize)]
pub struct MoveLineUpPayload {
    #[arg(
        long,
        short = 'c',
        value_name = "COUNT",
        default_value_t = 1,
        help = "Number of lines to move the cursor up."
    )]
    pub count: u16,
}

impl KeydoAction for MoveLineUp {
    const ID: &'static str = "keydo_simple_movement.move_line_up";
    const TITLE: &'static str = "Move Line Up";
    const DESCRIPTION: &'static str = "Move the cursor up by the given line count.";
    const CATEGORY: &'static str = "Movement";
    type Params = ParsedActionParams<MoveLineUpPayload>;
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(MoveLineUp, EditorNormal, move_line_up);

pub fn move_line_up(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<MoveLineUpPayload>,
    ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    editor.move_vertical(
        payload.params.count,
        Direction::Backward,
        VerticalMode::Textual,
        Movement::Move,
        &ctx.config().editor,
    );
    Ok(WidgetActionOutcome::Done)
}

pub struct MoveCharLeft;

#[derive(Parser, Debug, Clone, Serialize, Deserialize)]
pub struct MoveCharPayload {
    #[arg(
        long,
        short = 'c',
        value_name = "COUNT",
        default_value_t = 1,
        help = "Number of characters to move the cursor."
    )]
    pub count: u16,
}

impl KeydoAction for MoveCharLeft {
    const ID: &'static str = "keydo_simple_movement.move_char_left";
    const TITLE: &'static str = "Move Character Left";
    const DESCRIPTION: &'static str = "Move the cursor left by the given character count.";
    const CATEGORY: &'static str = "Movement";
    type Params = ParsedActionParams<MoveCharPayload>;
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(MoveCharLeft, EditorNormal, move_char_left);

pub fn move_char_left(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<MoveCharPayload>,
    _ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    editor.move_char_left(payload.params.count, Movement::Move);
    Ok(WidgetActionOutcome::Done)
}

pub struct MoveCharRight;

impl KeydoAction for MoveCharRight {
    const ID: &'static str = "keydo_simple_movement.move_char_right";
    const TITLE: &'static str = "Move Character Right";
    const DESCRIPTION: &'static str = "Move the cursor right by the given character count.";
    const CATEGORY: &'static str = "Movement";
    type Params = ParsedActionParams<MoveCharPayload>;
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(MoveCharRight, EditorNormal, move_char_right);

pub fn move_char_right(
    editor: &mut Editor,
    _widget_id: WidgetId,
    payload: &ParsedActionParams<MoveCharPayload>,
    _ctx: &mut InputContext<'_>,
) -> WidgetActionResult<Editor> {
    editor.move_char_right(payload.params.count, Movement::Move);
    Ok(WidgetActionOutcome::Done)
}
