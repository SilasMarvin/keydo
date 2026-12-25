//! View actions: scrolling and realigning the viewport without (much)
//! cursor movement.

use keydo_core::movement::Direction;
use keydo_core::movement::Movement;
use keydo_core::tui::widget::document::ViewAlign;

use super::editor_action;

editor_action!(
    AlignViewTop,
    "keydo_helix_movement.align_view_top",
    "Align View Top",
    "Scroll the view so the cursor's line is at the top of the viewport.",
    "View",
    |editor, _ctx| editor.align_view(ViewAlign::Top)
);

editor_action!(
    AlignViewCenter,
    "keydo_helix_movement.align_view_center",
    "Align View Center",
    "Scroll the view so the cursor's line is vertically centered.",
    "View",
    |editor, _ctx| editor.align_view(ViewAlign::Center)
);

editor_action!(
    AlignViewBottom,
    "keydo_helix_movement.align_view_bottom",
    "Align View Bottom",
    "Scroll the view so the cursor's line is at the bottom of the viewport.",
    "View",
    |editor, _ctx| editor.align_view(ViewAlign::Bottom)
);

editor_action!(
    CenterCursorColumn,
    "keydo_helix_movement.center_cursor_column",
    "Center Cursor Column",
    "Scroll the view so the cursor's column is horizontally centered.",
    "View",
    |editor, ctx, area, mode| editor.align_view_middle(area, mode, ctx.in_window())
);

editor_action!(
    ScrollUp,
    "keydo_helix_movement.scroll_up",
    "Scroll Up",
    "Scroll the view up one line.",
    "View",
    |editor, ctx, area, mode| editor.scroll_view(
        1,
        Direction::Backward,
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);

editor_action!(
    ScrollDown,
    "keydo_helix_movement.scroll_down",
    "Scroll Down",
    "Scroll the view down one line.",
    "View",
    |editor, ctx, area, mode| editor.scroll_view(
        1,
        Direction::Forward,
        Movement::Move,
        area,
        mode,
        ctx.in_window()
    )
);
