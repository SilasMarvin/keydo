use keydo_core::action::Action;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::ClientAction;
use keydo_core::line_ending::NATIVE_LINE_ENDING;
use keydo_core::register_action;
use keydo_core::tui::widget::editor::Editor;
use keydo_stdx::error::with_causes;

use crate::ClipboardCache;
use crate::ClipboardTarget;
use crate::YankRegister;
use crate::provider;
use crate::provider::WriteOutcome;
use crate::provider::osc52_sequence;
use crate::spawn;

pub struct Yank;

impl Action for Yank {
    const ID: &'static str = "keydo_clipboard.yank";
    const TITLE: &'static str = "Yank";
    const DESCRIPTION: &'static str = "Copy the selection to keydo's yank register.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(Yank, in *, yank_to_register);

pub struct YankToSystemClipboard;

impl Action for YankToSystemClipboard {
    const ID: &'static str = "keydo_clipboard.yank_to_system_clipboard";
    const TITLE: &'static str = "Yank to System Clipboard";
    const DESCRIPTION: &'static str = "Copy the selection to the system clipboard.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(YankToSystemClipboard, in *, yank_to_system_clipboard);

pub struct YankToPrimaryClipboard;

impl Action for YankToPrimaryClipboard {
    const ID: &'static str = "keydo_clipboard.yank_to_primary_clipboard";
    const TITLE: &'static str = "Yank to Primary Clipboard";
    const DESCRIPTION: &'static str =
        "Copy the selection to the primary clipboard (middle-click paste on X11 and Wayland).";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_action!(YankToPrimaryClipboard, in *, yank_to_system_primary);

fn yank_to_register(
    editor: &mut Editor,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    yank_into_register(editor, &mut ctx.global_mut());
    Ok(WidgetActionOutcome::done())
}

fn yank_to_system_clipboard(
    editor: &mut Editor,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    yank_to_system(editor, ctx, ClipboardTarget::System);
    Ok(WidgetActionOutcome::done())
}

fn yank_to_system_primary(
    editor: &mut Editor,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<Editor>>,
) -> anyhow::Result<WidgetActionOutcome<Editor>> {
    yank_to_system(editor, ctx, ClipboardTarget::Primary);
    Ok(WidgetActionOutcome::done())
}

/// Copy the selection into the yank register, one value per range.
pub fn yank_into_register(editor: &Editor, ctx: &mut CtxMut<'_, Global>) {
    let values = selection_values(editor);
    if values.iter().all(String::is_empty) {
        return;
    }

    if let Some(mut globals) = ctx.write_global_extensions() {
        globals.get_or_default::<YankRegister>().set(values);
    }
}

/// Cache the selection, then push it to the system clipboard off-thread.
///
/// Fire-and-forget: reaching the clipboard means spawning a process or a round trip to the client,
/// and the user should not wait on either before their next keystroke is handled.
fn yank_to_system(editor: &Editor, ctx: &mut CtxMut<'_, Of<Editor>>, target: ClipboardTarget) {
    // Multiple cursors have no faithful representation in a system clipboard, which holds one
    // flat string. Joining with newlines seems sensible. Native, not the buffer's: this text may
    // be leaving keydo for other applications on this machine.
    let content = selection_values(editor).join(NATIVE_LINE_ENDING.as_str());
    if content.is_empty() {
        return;
    }

    write_to_system_clipboard(content, &mut ctx.in_window_mut(), target);
}

pub fn write_to_system_clipboard<T: ToString>(
    content: T,
    ctx: &mut CtxMut<'_, InWindow>,
    target: ClipboardTarget,
) {
    let content = content.to_string();

    // Cached before the write is attempted so a paste inside keydo returns what the user yanked
    // even when the system clipboard is unreachable or write-only.
    if let Some(mut globals) = ctx.write_global_extensions() {
        globals.get_or_default::<ClipboardCache>().set(target, content.clone());
    }

    let window_id = ctx.window_id();
    let dispatch = ctx.dispatch().clone();
    spawn("keydo.clipboard-write", move || match provider().write(&content, target) {
        Ok(WriteOutcome::Written) => {}
        Ok(WriteOutcome::DelegateToTerminal) => {
            let sequence = osc52_sequence(&content, target);
            dispatch.dispatch_client_action_in(
                window_id,
                ClientAction::WriteTerminal(sequence.into_bytes()),
            );
        }
        Err(err) => {
            tracing::error!(provider = %provider().name(), "Could not set the clipboard: {}", with_causes(&err));
        }
    });
}

/// The text under each selection range.
///
/// A bare cursor already covers its grapheme, so this reads the range as given.
fn selection_values(editor: &Editor) -> Vec<String> {
    let buffer = editor.document().buffer().read();
    let slice = buffer.rope().slice(..);

    editor.document().selection().iter().map(|range| range.fragment(slice).into_owned()).collect()
}
