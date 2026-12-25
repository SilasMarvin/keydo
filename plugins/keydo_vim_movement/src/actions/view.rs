//! Scrolling, and motions to what is in view.

use keydo_core::mode::ModeId;
use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::tui::widget::document::ViewAlign;
use keydo_core::tui::widget::editor::Editor;

use super::editor_action;
use crate::engine::EditorCtx;
use crate::engine::cancel;
use crate::engine::in_view;
use crate::engine::motion;
use crate::engine::take_pending;
use crate::engine::typed_count;
use crate::motion::Motion;

fn scroll(editor: &mut Editor, ctx: &mut EditorCtx<'_>, direction: Direction) {
    let lines = take_pending(ctx).count.unwrap_or(1).min(u16::MAX.into()) as u16;
    in_view(editor, ctx, |editor, ctx, area, mode| {
        editor.scroll_view(lines, direction, Movement::Move, area, Some(mode), ctx.in_window());
    });
}

/// Goes `lines` of the view's height and the count typed.
fn page(
    editor: &mut Editor,
    ctx: &mut EditorCtx<'_>,
    direction: Direction,
    lines: fn(usize, Option<usize>) -> usize,
) {
    let count = take_pending(ctx).count;
    in_view(editor, ctx, |editor, ctx, area, mode| {
        let lines = lines(area.height.into(), count);
        move_lines(editor, ctx, direction, lines.max(1), area, mode);
    });
}

/// Goes to the `count`th line of the view from its top or bottom.
fn window_line(editor: &mut Editor, ctx: &mut EditorCtx<'_>, from: ViewAlign) {
    let count = take_pending(ctx).count.unwrap_or(1);
    let inward = if from == ViewAlign::Bottom { Direction::Backward } else { Direction::Forward };
    in_view(editor, ctx, |editor, ctx, area, mode| {
        editor.goto_window(from, Movement::Move, area, Some(mode), ctx.in_window());
        let within = count.min(area.height.into()).saturating_sub(1);
        if within > 0 && from != ViewAlign::Center {
            move_lines(editor, ctx, inward, within, area, mode);
        }
    });
}

fn move_lines(
    editor: &mut Editor,
    ctx: &EditorCtx<'_>,
    direction: Direction,
    lines: usize,
    area: Rect,
    mode: ModeId,
) {
    let lines = lines.min(u16::MAX.into()) as u16;
    let (stay, mode) = (Movement::Move, Some(mode));
    match direction {
        Direction::Forward => editor.move_line_down(lines, stay, area, mode, ctx.in_window()),
        Direction::Backward => editor.move_line_up(lines, stay, area, mode, ctx.in_window()),
    }
}

/// Scrolls the cursor's line to a place in the view, going to the line a count names first.
fn align(editor: &mut Editor, ctx: &mut EditorCtx<'_>, to: ViewAlign) {
    if typed_count(ctx).is_some() {
        motion(editor, ctx, Motion::LastLine);
    }
    cancel(ctx);
    editor.align_view(to);
}

editor_action!(
    HalfPageDown,
    "half_page_down",
    "Half Page Down",
    "Go down half the height of the view, or a count of lines.",
    "View",
    |editor, ctx| page(editor, ctx, Direction::Forward, |height, count| count
        .unwrap_or(height / 2))
);

editor_action!(
    HalfPageUp,
    "half_page_up",
    "Half Page Up",
    "Go up half the height of the view, or a count of lines.",
    "View",
    |editor, ctx| page(editor, ctx, Direction::Backward, |height, count| count
        .unwrap_or(height / 2))
);

editor_action!(
    PageDown,
    "page_down",
    "Page Down",
    "Go down the height of the view, a count of times.",
    "View",
    |editor, ctx| page(editor, ctx, Direction::Forward, |height, count| height
        .saturating_mul(count.unwrap_or(1)))
);

editor_action!(
    PageUp,
    "page_up",
    "Page Up",
    "Go up the height of the view, a count of times.",
    "View",
    |editor, ctx| page(editor, ctx, Direction::Backward, |height, count| height
        .saturating_mul(count.unwrap_or(1)))
);

editor_action!(
    ScrollDown,
    "scroll_down",
    "Scroll Down",
    "Scroll the view down a count of lines.",
    "View",
    |editor, ctx| scroll(editor, ctx, Direction::Forward)
);

editor_action!(
    ScrollUp,
    "scroll_up",
    "Scroll Up",
    "Scroll the view up a count of lines.",
    "View",
    |editor, ctx| scroll(editor, ctx, Direction::Backward)
);

editor_action!(
    AlignTop,
    "align_top",
    "Align Top",
    "Scroll the cursor's line to the top of the view.",
    "View",
    |editor, ctx| align(editor, ctx, ViewAlign::Top)
);

editor_action!(
    AlignCenter,
    "align_center",
    "Align Center",
    "Scroll the cursor's line to the middle of the view.",
    "View",
    |editor, ctx| align(editor, ctx, ViewAlign::Center)
);

editor_action!(
    AlignBottom,
    "align_bottom",
    "Align Bottom",
    "Scroll the cursor's line to the bottom of the view.",
    "View",
    |editor, ctx| align(editor, ctx, ViewAlign::Bottom)
);

editor_action!(
    WindowTop,
    "window_top",
    "Window Top",
    "Go to the top line of the view, or a count of lines from it.",
    "Movement",
    |editor, ctx| window_line(editor, ctx, ViewAlign::Top)
);

editor_action!(
    WindowMiddle,
    "window_middle",
    "Window Middle",
    "Go to the middle line of the view.",
    "Movement",
    |editor, ctx| window_line(editor, ctx, ViewAlign::Center)
);

editor_action!(
    WindowBottom,
    "window_bottom",
    "Window Bottom",
    "Go to the bottom line of the view, or a count of lines from it.",
    "Movement",
    |editor, ctx| window_line(editor, ctx, ViewAlign::Bottom)
);
