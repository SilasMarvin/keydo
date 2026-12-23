//! Formatting a buffer when asked, without saving it.

use std::path::Path;
use std::sync::Arc;

use super::FormatRequest;
use super::Purpose;
use super::jobs;
use super::jobs::FormatJob;
use super::jobs::Outcome;
use super::jobs::Stale;
use crate::buffer::save::file_name;
use crate::buffer::shared::SharedBuffer;
use crate::context::CtxMut;
use crate::context::Global;
use crate::context::Of;
use crate::history::RevisionSelections;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::tui::widget::editor::Editor;
use crate::window::WindowId;

/// The window a format was asked for in, whose selection the edit records for undo.
pub(crate) struct Origin {
    window: WindowId,
}

/// Formats the buffer `editor` shows without saving it. The edit is one undo step that records
/// this window's selection as it is when the edit lands, so undoing it here puts that back.
///
/// A buffer whose language has no formatter, or one already formatting for a save, is left
/// alone with a notification saying why. An earlier format of the buffer is cancelled.
pub fn request_format(editor: &Editor, ctx: &mut CtxMut<'_, Of<Editor>>) {
    let buffer = editor.document().buffer();
    let store = Arc::clone(&ctx.buffers().0);
    let notify = |message: String| {
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(message));
    };
    let guard = buffer.write();
    let path = guard.source.path().map(Path::to_owned);
    let name = display_name(path.as_deref());
    if guard.format_job.as_ref().is_some_and(|job| matches!(job.purpose, Purpose::Save(_))) {
        return notify(format!("{name} is already being formatted to save it"));
    }
    let language = guard.language.as_ref().map(|state| Arc::clone(&state.config));
    let formatters = ctx.runtime().formatters().of(language.as_deref());
    let Some(language) = language.filter(|_| !formatters.is_empty()) else {
        return notify(format!("{name} has no formatter"));
    };
    let editor_config = &ctx.config().editor;
    let timeout = guard.format_config(editor_config).timeout;
    let root = ctx.root_of(path.as_deref());
    let line_ending = guard.line_ending;
    let request = jobs::request_for(&guard, path, language, line_ending, editor_config, root);
    let purpose = Purpose::Format(Origin { window: ctx.window_id() });
    let job = FormatJob::new(&guard, request, &formatters, timeout, purpose);
    jobs::start(buffer, guard, job, &store.formatting);
}

/// A format asked for in a window whose request has ended.
pub(crate) struct Answer {
    pub(crate) request: FormatRequest,
    pub(crate) source_generation: u64,
    pub(crate) origin: Origin,
}

/// Applies a format asked for in a window, if the buffer is still at the text it was asked for.
pub(crate) fn resolve(
    buffer: &SharedBuffer,
    answer: Answer,
    formatter: &str,
    outcome: Outcome,
    ctx: &mut CtxMut<'_, Global>,
) {
    let Answer { request, source_generation, origin } = answer;
    let name = display_name(request.path.as_deref());
    let notify = |message: String| {
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(message));
    };
    // Read before the buffer is locked: the window's editor reads its buffer.
    let window = ctx.read_only().window_by_id(origin.window);
    let before =
        window.and_then(|window| window.window().selection_over(request.buffer_id).cloned());
    let mut guard = buffer.write();
    match jobs::stale(&request, source_generation, &guard) {
        Some(Stale::Moved) => {
            tracing::debug!(file = name, "dropping a format: the buffer moved to another file");
            return;
        }
        Some(Stale::Edited) => {
            return notify(format!(
                "{name} not formatted: it changed while {formatter} was formatting"
            ));
        }
        None => {}
    }
    let output = match outcome {
        Outcome::Formatted(output) => output,
        Outcome::Unavailable(why) | Outcome::Failed(why) => {
            return notify(format!("{name} not formatted: {why}"));
        }
    };
    let changes = match output.changes(&request.text, guard.line_ending) {
        Ok(changes) => changes,
        Err(why) => return notify(format!("{name} not formatted: {formatter} failed: {why}")),
    };
    if changes.is_empty() {
        return;
    }
    let languages = ctx.runtime().languages();
    let applied = match before {
        Some(before) => {
            let after = before.clone().map(&changes);
            let selections = RevisionSelections { window: origin.window, before, after };
            guard.apply_in(&changes, request.epoch, selections, languages)
        }
        // The window closed or shows another buffer: there is no selection to restore.
        None => guard.apply(&changes, request.epoch, languages),
    };
    if let Err(err) = applied {
        tracing::error!("Could not apply a format: {err}");
    }
}

/// The name to tell the user a buffer by.
fn display_name(path: Option<&Path>) -> String {
    path.map_or_else(|| "This buffer".to_owned(), file_name)
}
