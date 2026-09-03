use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::graphemes::next_grapheme_boundary;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::register_widget_action_in;
use keydo_core::selection::Range;
use keydo_core::server::ServerAction;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;
use ropey::RopeSlice;

use crate::ClipboardCache;
use crate::ClipboardTarget;
use crate::YankRegister;
use crate::provider;
use crate::provider::WriteOutcome;
use crate::provider::osc52_sequence;
use crate::spawn;

pub struct Yank;

impl KeydoAction for Yank {
    const ID: &'static str = "keydo_clipboard.yank";
    const TITLE: &'static str = "Yank";
    const DESCRIPTION: &'static str = "Copy the selection to keydo's yank register.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(Yank, *, yank_to_register);

pub struct YankToSystemClipboard;

impl KeydoAction for YankToSystemClipboard {
    const ID: &'static str = "keydo_clipboard.yank_to_system_clipboard";
    const TITLE: &'static str = "Yank To System Clipboard";
    const DESCRIPTION: &'static str = "Copy the selection to the system clipboard.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(YankToSystemClipboard, *, yank_to_system_clipboard);

pub struct YankToSystemPrimary;

impl KeydoAction for YankToSystemPrimary {
    const ID: &'static str = "keydo_clipboard.yank_to_system_primary";
    const TITLE: &'static str = "Yank To System Primary Selection";
    const DESCRIPTION: &'static str =
        "Copy the selection to the primary selection (middle-click paste on X11 and Wayland).";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(YankToSystemPrimary, *, yank_to_system_primary);

fn yank_to_register(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    yank_into_register(editor, ctx);
    Ok(WidgetActionOutcome::Done)
}

fn yank_to_system_clipboard(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    yank_to_system(editor, ctx, ClipboardTarget::System);
    Ok(WidgetActionOutcome::Done)
}

fn yank_to_system_primary(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    yank_to_system(editor, ctx, ClipboardTarget::Primary);
    Ok(WidgetActionOutcome::Done)
}

/// Copy the selection into the yank register, one value per range.
pub fn yank_into_register(editor: &Editor, ctx: &mut dyn ExecutionContext) {
    let values = selection_values(editor);
    if values.iter().all(String::is_empty) {
        return;
    }

    ctx.globals().write().get_or_default::<YankRegister>().set(values);
}

/// Cache the selection, then push it to the system clipboard off-thread.
///
/// Fire-and-forget: reaching the clipboard means spawning a process or a round trip to the client,
/// and the user should not wait on either before their next keystroke is handled.
fn yank_to_system(editor: &Editor, ctx: &mut dyn ExecutionContext, target: ClipboardTarget) {
    // Multiple cursors have no faithful representation in a system clipboard, which holds one
    // flat string. Joining with newlines seems sensible. Native, not the buffer's: this text may
    // be leaving keydo for other applications on this machine.
    let content = selection_values(editor).join(NATIVE_LINE_ENDING.as_str());
    if content.is_empty() {
        return;
    }

    write_to_system_clipboard(content, ctx, target);
}

pub fn write_to_system_clipboard<T: ToString>(
    content: T,
    ctx: &mut dyn ExecutionContext,
    target: ClipboardTarget,
) {
    let content = content.to_string();

    // Cached before the write is attempted so a paste inside keydo returns what the user yanked
    // even when the system clipboard is unreachable or write-only.
    ctx.globals().write().get_or_default::<ClipboardCache>().set(target, content.clone());

    let dispatch = ctx.dispatch().clone();
    spawn("keydo.clipboard-write", move || match provider().write(&content, target) {
        Ok(WriteOutcome::Written) => {}
        Ok(WriteOutcome::DelegateToTerminal) => {
            let sequence = osc52_sequence(&content, target);
            dispatch.dispatch_server_action(ServerAction::WriteTerminal(sequence.into_bytes()));
        }
        Err(err) => {
            tracing::error!(provider = %provider().name(), "Failed to set the clipboard: {err}");
        }
    });
}

/// The text under each selection range.
fn selection_values(editor: &Editor) -> Vec<String> {
    let buffer = editor.document.buffer.read();
    let slice = buffer.rope.slice(..);

    editor
        .document
        .selection()
        .iter()
        .map(|range| cursor_range(slice, range).fragment(slice).into_owned())
        .collect()
}

/// What the block cursor covers: the selection, or the grapheme it sits on when there is none.
///
/// The same rule the editor deletes by, so a bare cursor yanks and replaces exactly the character
/// drawn under it.
pub(crate) fn cursor_range(slice: RopeSlice, range: &Range) -> Range {
    if range.is_empty() {
        Range::new(range.from(), next_grapheme_boundary(slice, range.from()))
    } else {
        *range
    }
}
