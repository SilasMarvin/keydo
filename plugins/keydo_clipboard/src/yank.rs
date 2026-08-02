use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::register_widget_action_in;
use keydo_core::server::ServerAction;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use crate::ClipboardCache;
use crate::ClipboardTarget;
use crate::provider;
use crate::provider::WriteOutcome;
use crate::provider::osc52_sequence;
use crate::spawn;

pub struct YankToClipboard;

impl KeydoAction for YankToClipboard {
    const ID: &'static str = "keydo_clipboard.yank_to_clipboard";
    const TITLE: &'static str = "Yank To Clipboard";
    const DESCRIPTION: &'static str = "Copy the selection to the system clipboard.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(YankToClipboard, *, yank_to_clipboard);

pub struct YankToPrimary;

impl KeydoAction for YankToPrimary {
    const ID: &'static str = "keydo_clipboard.yank_to_primary";
    const TITLE: &'static str = "Yank To Primary Selection";
    const DESCRIPTION: &'static str =
        "Copy the selection to the primary selection (middle-click paste on X11 and Wayland).";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(YankToPrimary, *, yank_to_primary);

fn yank_to_clipboard(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    yank(editor, ctx, ClipboardTarget::System);
    Ok(WidgetActionOutcome::Done)
}

fn yank_to_primary(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    yank(editor, ctx, ClipboardTarget::Primary);
    Ok(WidgetActionOutcome::Done)
}

/// Cache the selection, then push it to the system clipboard off-thread.
///
/// Fire-and-forget: reaching the clipboard means spawning a process or a round trip to the client,
/// and the user should not wait on either before their next keystroke is handled.
fn yank(editor: &mut Editor, ctx: &mut dyn ExecutionContext, target: ClipboardTarget) {
    let content = selection_text(editor);
    if content.is_empty() {
        return;
    }
    tracing::debug!(
        ?target,
        chars = content.chars().count(),
        line_breaks = content.matches('\n').count(),
        "Yanking the selection"
    );
    tracing::trace!(?target, text = ?content, "Yanked text");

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

/// The selected text, one selection per line when there are several.
///
/// Multiple cursors have no faithful representation in a system clipboard, which holds one flat
/// string. Joining with newlines seems sensible.
fn selection_text(editor: &Editor) -> String {
    let buffer = editor.document.buffer.read();
    let rope = buffer.rope.slice(..);
    // Native, not the buffer's: this text may be leaving keydo for other applications on this
    // machine.
    let line_ending = NATIVE_LINE_ENDING.as_str();

    let mut ranges = editor.document.selection().ranges().iter().peekable();
    let mut text = String::new();
    while let Some(range) = ranges.next() {
        text.push_str(&range.fragment(rope));
        if ranges.peek().is_some() {
            text.push_str(line_ending);
        }
    }
    text
}
