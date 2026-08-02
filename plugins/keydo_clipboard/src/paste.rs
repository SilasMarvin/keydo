use std::sync::Arc;

use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::input::TextInsertConfig;
use keydo_core::input::TextIntent;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::editor::Editor;

use crate::ClipboardCache;
use crate::ClipboardContents;
use crate::ClipboardRead;
use crate::ClipboardTarget;
use crate::provider;
use crate::provider::ClipboardError;
use crate::spawn;

pub struct PasteFromClipboard;

impl KeydoAction for PasteFromClipboard {
    const ID: &'static str = "keydo_clipboard.paste_from_clipboard";
    const TITLE: &'static str = "Paste From Clipboard";
    const DESCRIPTION: &'static str = "Insert the system clipboard's contents at the selection.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(PasteFromClipboard, *, paste_from_clipboard);

pub struct PasteFromPrimary;

impl KeydoAction for PasteFromPrimary {
    const ID: &'static str = "keydo_clipboard.paste_from_primary";
    const TITLE: &'static str = "Paste From Primary Selection";
    const DESCRIPTION: &'static str = "Insert the primary selection's contents at the selection.";
    const CATEGORY: &'static str = "Clipboard";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(PasteFromPrimary, *, paste_from_primary);

fn paste_from_clipboard(
    _editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    request_paste(ctx, ClipboardTarget::System);
    Ok(WidgetActionOutcome::Done)
}

fn paste_from_primary(
    _editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<Editor> {
    request_paste(ctx, ClipboardTarget::Primary);
    Ok(WidgetActionOutcome::Done)
}

/// Read the clipboard off-thread; [`apply`] does the insert when the result arrives.
fn request_paste(ctx: &mut dyn ExecutionContext, target: ClipboardTarget) {
    // Read here, where the globals bag is in reach, so the worker has a fallback for providers
    // that cannot read.
    let cached = ctx
        .globals()
        .read()
        .get::<ClipboardCache>()
        .map(|cache| cache.get(target).to_string())
        .unwrap_or_default();

    let dispatch = ctx.dispatch().clone();
    spawn("keydo.clipboard-read", move || {
        let text = match provider().read(target) {
            Ok(text) => text,
            Err(ClipboardError::ReadingNotSupported { provider }) => {
                // The normal state of every SSH session, not a failure worth surfacing.
                tracing::debug!(%provider, "Clipboard provider cannot read; using the local cache");
                cached
            }
            Err(err) => {
                tracing::error!(
                    provider = %provider().name(),
                    "Failed to read the clipboard, using the local cache: {err}"
                );
                cached
            }
        };

        dispatch.dispatch_event::<ClipboardRead>(ClipboardContents { target, text });
    });
}

/// Insert delivered clipboard contents at the focused editor's selection.
pub(crate) fn apply(contents: &ClipboardContents, ctx: &mut dyn ExecutionContext) {
    if contents.text.is_empty() {
        return;
    }
    tracing::debug!(
        target = ?contents.target,
        chars = contents.text.chars().count(),
        line_breaks = contents.text.matches('\n').count(),
        "Pasting clipboard contents"
    );
    tracing::trace!(target = ?contents.target, text = ?contents.text, "Pasted text");

    let Some(handle) = ctx.window().focused_widget().typed::<Editor>() else {
        // Focus moved to a non-editor widget while the read was in flight. Dropping the paste is
        // right: the text belongs at a selection that no longer has the keyboard.
        return;
    };

    let text = contents.text.clone();
    let insert = TextInsertConfig::from(&ctx.config().editor);
    let runtime = Arc::clone(ctx.runtime());

    ctx.window().with_focus(handle.handle, move |editor: &mut Editor| {
        let intent = TextIntent::Paste(text.into());
        let transaction = {
            let buffer = editor.document.buffer.read();
            intent.to_transaction(&buffer.rope, editor.document.selection(), insert)
        };
        if let Some(transaction) = transaction {
            editor.apply_change(transaction, intent.coalesces_with_history(), &runtime);
        }
    });
}
