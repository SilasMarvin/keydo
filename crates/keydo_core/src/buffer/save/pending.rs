//! Saves waiting for a formatter: what each writes once it answers, times out or is overtaken.

use std::path::Path;
use std::sync::Arc;

use ropey::Rope;

use super::AfterWrite;
use super::SaveBufferError;
use super::cleanup;
use super::file_name;
use super::queue_write;
use super::take_queued;
use super::target::Destination;
use super::target::Finish;
use crate::buffer::core::Buffer;
use crate::buffer::disk::QueuedSave;
use crate::buffer::disk::Snapshot;
use crate::buffer::shared::SharedBuffer;
use crate::config::FormatConfig;
use crate::context::CtxMut;
use crate::context::CtxScope;
use crate::diff;
use crate::dispatch::DispatchBus;
use crate::formatting::FormatRequest;
use crate::formatting::Purpose;
use crate::formatting::jobs::FormatJob;
use crate::formatting::jobs::Outcome;
use crate::formatting::jobs::Stale;
use crate::line_ending::LineEnding;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

/// A save waiting for its format, with the text as it was when the save was asked for.
pub(crate) struct SaveJob {
    pub(crate) snapshot: Snapshot,
    /// The cleanups to compose with the format.
    pub(crate) format: FormatConfig,
    pub(crate) line_ending: LineEnding,
    pub(crate) after: AfterWrite,
    /// The new path of a Save As, taken only once it is written.
    pub(crate) destination: Option<Destination>,
    /// Reports a save the buffer drops, such as on reload, where there is no context.
    pub(crate) dispatch: DispatchBus,
}

/// `text` with `formatted` and then the cleanups `format` asks for applied, and the changes that
/// make it from `text`, if any.
pub(crate) fn cleaned(
    text: &Rope,
    formatted: Option<&ChangeSet>,
    format: &FormatConfig,
    line_ending: LineEnding,
) -> (Rope, Option<ChangeSet>) {
    let mut cleaned = text.clone();
    if let Some(formatted) = formatted {
        Transaction::from(formatted.clone()).apply(&mut cleaned);
    }
    if let Some(cleanup) = cleanup::changes(&cleaned, format, line_ending) {
        Transaction::from(cleanup).apply(&mut cleaned);
    }
    let changes = diff::changes(text, &cleaned);
    (cleaned, (!changes.is_empty()).then_some(changes))
}

/// Writes a save whose format ended with `outcome`: formatted and cleaned up as one undo step if
/// the buffer is still at the text the save was asked for, otherwise that text as it was.
pub(crate) fn resolve(
    buffer: &SharedBuffer,
    request: FormatRequest,
    source_generation: u64,
    save: SaveJob,
    formatter: &str,
    outcome: Outcome,
    ctx: &mut CtxMut<'_, crate::context::Global>,
) {
    let guard = buffer.write();
    match crate::formatting::jobs::stale(&request, source_generation, &guard) {
        Some(Stale::Moved) => {
            drop(guard);
            tracing::debug!(buffer = request.buffer_id, "the buffer moved while it was formatting");
            if save.destination.is_some() {
                save.after.failed(SaveBufferError::SourceChanged, &save.dispatch);
            } else {
                // The write's own check refuses a snapshot of the buffer's earlier file.
                write_unformatted(buffer, save, None, ctx);
            }
            return;
        }
        Some(Stale::Edited) => {
            drop(guard);
            let why = format!("it changed while {formatter} was formatting");
            return write_unformatted(buffer, save, Some(why), ctx);
        }
        None => {}
    }
    let SaveJob { snapshot, format, line_ending, mut after, destination, dispatch } = save;
    let name = request.path.as_deref().map_or_else(String::new, file_name);
    let formatted = match outcome {
        Outcome::Formatted(output) => match output.changes(&request.text, line_ending) {
            Ok(changes) => Some(changes),
            Err(why) => {
                after.unformatted(&name, &format!("{formatter} failed: {why}"), &dispatch);
                None
            }
        },
        Outcome::Unavailable(why) => {
            tracing::debug!(file = name, "saving unformatted: {why}");
            None
        }
        Outcome::Failed(why) => {
            after.unformatted(&name, &why, &dispatch);
            None
        }
    };
    let (text, changes) = cleaned(&request.text, formatted.as_ref(), &format, line_ending);
    drop(snapshot);
    match destination {
        None => {
            let mut guard = guard;
            if let Some(changes) = &changes {
                cleanup::commit(&mut guard, changes, request.epoch, ctx.runtime().languages());
            }
            let snapshot = Snapshot::take(&mut guard);
            let (queued, waiting) = take_queued(&mut guard);
            after.merge(queued);
            queue_write(buffer, guard, snapshot, dispatch, after, waiting);
        }
        Some(destination) => {
            drop(guard);
            let finish = Finish::Apply { changes, epoch: request.epoch };
            write_destination(destination, &text, finish, after, ctx);
        }
    }
}

fn write_destination<S: CtxScope>(
    destination: Destination,
    text: &Rope,
    finish: Finish,
    after: AfterWrite,
    ctx: &mut CtxMut<'_, S>,
) {
    let store = Arc::clone(&ctx.buffers().0);
    match destination.write(text, finish, &store, ctx.runtime().languages()) {
        Ok(()) => after.succeeded(ctx.dispatch()),
        Err(err) => after.failed(err, ctx.dispatch()),
    }
}

/// Writes the snapshot the save was asked for exactly as it was, with `why` it was not formatted.
/// Neither the format nor the whitespace cleanups are applied: the buffer may have moved past
/// that text, so no edit made from it can be committed.
pub(crate) fn write_unformatted<S: CtxScope>(
    buffer: &SharedBuffer,
    save: SaveJob,
    why: Option<String>,
    ctx: &mut CtxMut<'_, S>,
) {
    let SaveJob { snapshot, mut after, destination, dispatch, .. } = save;
    if let Some(why) = why {
        let name = match &destination {
            Some(destination) => file_name(destination.path()),
            None => buffer.read().source.path().map_or_else(String::new, file_name),
        };
        after.unformatted(&name, &why, &dispatch);
    }
    match destination {
        None => {
            let mut guard = buffer.write();
            let (queued, waiting) = take_queued(&mut guard);
            after.merge(queued);
            queue_write(buffer, guard, snapshot, dispatch, after, waiting);
        }
        Some(destination) => {
            let text = snapshot.text.clone();
            write_destination(destination, &text, Finish::Saved(snapshot), after, ctx);
        }
    }
}

/// Writes `buffer`'s pending save, if any, unformatted, so what is asked of the buffer next
/// starts from it; cancels a pending format asked for in a window.
pub(crate) fn flush_pending<S: CtxScope>(buffer: &SharedBuffer, ctx: &mut CtxMut<'_, S>) {
    flush(buffer, |_| true, ctx);
}

/// Writes `buffer`'s pending Save As, if any, so a save asked for after it goes to its new path.
pub(crate) fn flush_destination<S: CtxScope>(buffer: &SharedBuffer, ctx: &mut CtxMut<'_, S>) {
    let to_destination =
        |job: &FormatJob| matches!(&job.purpose, Purpose::Save(save) if save.destination.is_some());
    flush(buffer, to_destination, ctx);
}

fn flush<S: CtxScope>(
    buffer: &SharedBuffer,
    which: impl Fn(&FormatJob) -> bool,
    ctx: &mut CtxMut<'_, S>,
) {
    let job = {
        let mut guard = buffer.write();
        if !guard.format_job.as_ref().is_some_and(&which) {
            return;
        }
        guard.format_job.take().expect("checked above")
    };
    let formatter = job.formatter().to_owned();
    match job.purpose {
        Purpose::Save(save) => {
            let why = format!("it was saved again before {formatter} answered");
            write_unformatted(buffer, *save, Some(why), ctx);
        }
        Purpose::Format(_) => {
            let path = buffer.read().source.path().map(Path::to_owned);
            let name = path.as_deref().map_or_else(|| "This buffer".to_owned(), file_name);
            let message = format!("{name} not formatted: it was saved before {formatter} answered");
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(message));
        }
    }
}

/// Joins a save of `buffer` to its pending format when that format is of the text as it stands,
/// so the save writes the format's result; otherwise cancels the format and gives `after` back,
/// merged with what a cancelled save would have run.
///
/// A pending Save As must be written first, with [`flush_destination`].
pub(crate) fn join(
    buffer: &mut Buffer,
    after: AfterWrite,
    format: &FormatConfig,
    dispatch: &DispatchBus,
) -> Result<(), AfterWrite> {
    let Some(mut job) = buffer.format_job.take() else { return Err(after) };
    if let Some(stale) = job.staleness(buffer) {
        let formatter = job.formatter().to_owned();
        return Err(match job.purpose {
            // This save writes the newer text and runs what the older one would have.
            Purpose::Save(save) => {
                let mut merged = save.after;
                merged.merge(after);
                merged
            }
            Purpose::Format(_) => {
                if matches!(stale, Stale::Edited) {
                    let name = buffer.source.path().map_or_else(String::new, file_name);
                    let message = format!(
                        "{name} not formatted: it changed while {formatter} was formatting"
                    );
                    dispatch.dispatch_event::<UserNotification>(Notification::warning(message));
                }
                after
            }
        });
    }
    match &mut job.purpose {
        Purpose::Save(save) => save.after.merge(after),
        Purpose::Format(_) => {
            let (mut joined, _) = take_queued(buffer);
            joined.merge(after);
            let save = SaveJob {
                snapshot: Snapshot::take(buffer),
                format: format.clone(),
                line_ending: buffer.line_ending,
                after: joined,
                destination: None,
                dispatch: dispatch.clone(),
            };
            job.purpose = Purpose::Save(Box::new(save));
        }
    }
    buffer.format_job = Some(job);
    Ok(())
}

/// Drops the saves a reload of `buffer` overtook, the queued one and any waiting for its format,
/// with a notification and without their continuations, so a save-then-quit does not wait for a
/// write that never comes. A format asked for in a window ends silently.
pub(crate) fn reloaded(buffer: &mut Buffer) {
    let name = buffer.source.path().map_or_else(String::new, file_name);
    if let Some(queued) = buffer.queued_save.take()
        && queued.snapshot.source_generation == buffer.source_generation()
    {
        let QueuedSave { after, dispatch, .. } = *queued;
        after.discarded(&name, &dispatch);
    }
    let Some(job) = buffer.format_job.take() else { return };
    let Purpose::Save(save) = job.purpose else { return };
    let SaveJob { after, destination, dispatch, .. } = *save;
    match destination {
        None => after.discarded(&name, &dispatch),
        Some(destination) => {
            after.failed(SaveBufferError::Reloaded, &dispatch);
            // The caller holds the buffer's lock, which a handle must not be dropped under.
            destination.release_later();
        }
    }
}
