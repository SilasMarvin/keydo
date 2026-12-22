//! Format jobs: at most one per buffer, from the request to the write or the edit.

use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ahash::AHashMap;
use parking_lot::Mutex;
use ropey::Rope;

use super::FormatError;
use super::FormatMessage;
use super::FormatOutput;
use super::FormatPort;
use super::FormatReply;
use super::FormatRequest;
use super::FormatRequested;
use super::IN_FLIGHT_PER_FORMATTER;
use super::MessageKind;
use super::Parcel;
use crate::buffer::BufferId;
use crate::buffer::core::Buffer;
use crate::buffer::disk::Snapshot;
use crate::buffer::save::AfterWrite;
use crate::buffer::save::SaveBufferError;
use crate::buffer::save::cleanup;
use crate::buffer::save::queue_write;
use crate::buffer::save::take_pending;
use crate::buffer::save::target::Destination;
use crate::buffer::save::target::Finish;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferStore;
use crate::config::EditorConfig;
use crate::config::FormatConfig;
use crate::context::CtxMut;
use crate::context::CtxScope;
use crate::context::Global;
use crate::context::Of;
use crate::diff;
use crate::history::RevisionSelections;
use crate::line_ending::LineEnding;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::selection::Selection;
use crate::syntax::config::LanguageConfig;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::window::WindowId;

/// Names one request: answers and timeouts for any other are stale.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ticket {
    request: u64,
    buffer_id: BufferId,
    epoch: u64,
    source_generation: u64,
}

fn next_request() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A buffer's pending format, kept on the buffer.
pub(crate) struct FormatJob {
    request: FormatRequest,
    /// The formatters still to try, the one asked or to ask first.
    formatters: VecDeque<&'static str>,
    sent: Option<Sent>,
    source_generation: u64,
    timeout: Duration,
    purpose: Purpose,
}

/// The request a formatter has; dropping it cancels the reply.
struct Sent {
    request: u64,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Sent {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

enum Purpose {
    Save(Box<SaveJob>),
    /// Asked for in a window, whose selection the edit records for undo.
    Format {
        window: WindowId,
        selection: Selection,
    },
}

/// A save waiting for its format, with the text as it was when the save was asked for.
pub(crate) struct SaveJob {
    pub(crate) snapshot: Snapshot,
    /// The cleanups to compose with the format.
    pub(crate) format: FormatConfig,
    pub(crate) line_ending: LineEnding,
    pub(crate) after: AfterWrite,
    /// The new path of a Save As, taken only once it is written.
    pub(crate) destination: Option<Destination>,
}

impl FormatJob {
    pub(crate) fn save(
        request: FormatRequest,
        formatters: &[&'static str],
        format: &FormatConfig,
        source_generation: u64,
        save: SaveJob,
    ) -> Self {
        Self {
            request,
            formatters: formatters.iter().copied().collect(),
            sent: None,
            source_generation,
            timeout: format.timeout,
            purpose: Purpose::Save(Box::new(save)),
        }
    }

    /// What a save superseding this job takes over: the continuations of a save; nothing of a
    /// format asked for in a window.
    pub(crate) fn into_save_after(self) -> Option<AfterWrite> {
        match self.purpose {
            Purpose::Save(save) => {
                if save.destination.is_some() {
                    tracing::error!("a pending Save As was superseded without being written");
                }
                Some(save.after)
            }
            Purpose::Format { .. } => None,
        }
    }

    fn saves_to_destination(&self) -> bool {
        matches!(&self.purpose, Purpose::Save(save) if save.destination.is_some())
    }
}

/// The requests waiting their turn, and those a formatter has. Each holds its buffer, so a job
/// whose buffer closed still ends.
#[derive(Default)]
pub(crate) struct Requests(Mutex<Queue>);

#[derive(Default)]
struct Queue {
    waiting: VecDeque<SharedBuffer>,
    in_flight: AHashMap<u64, InFlight>,
}

struct InFlight {
    formatter: &'static str,
    buffer: SharedBuffer,
}

impl Requests {
    fn wait(&self, buffer: SharedBuffer) {
        self.0.lock().waiting.push_back(buffer);
    }

    fn has_waiting(&self) -> bool {
        !self.0.lock().waiting.is_empty()
    }

    fn take_waiting(&self) -> VecDeque<SharedBuffer> {
        std::mem::take(&mut self.0.lock().waiting)
    }

    /// Puts `held` back ahead of anything queued since, in their order.
    fn hold(&self, held: Vec<SharedBuffer>) {
        let mut queue = self.0.lock();
        for buffer in held.into_iter().rev() {
            queue.waiting.push_front(buffer);
        }
    }

    fn in_flight(&self, formatter: &str) -> usize {
        self.0.lock().in_flight.values().filter(|sent| sent.formatter == formatter).count()
    }

    fn start(&self, request: u64, formatter: &'static str, buffer: SharedBuffer) {
        self.0.lock().in_flight.insert(request, InFlight { formatter, buffer });
    }

    /// Frees `request`'s place, returning its buffer the first time only.
    fn finish(&self, request: u64) -> Option<SharedBuffer> {
        self.0.lock().in_flight.remove(&request).map(|sent| sent.buffer)
    }

    /// Every buffer with a request waiting or in flight, once each.
    fn drain(&self) -> Vec<SharedBuffer> {
        let Queue { waiting, in_flight } = &mut *self.0.lock();
        let in_flight = in_flight.drain().map(|(_, sent)| sent.buffer);
        let mut buffers: Vec<SharedBuffer> = waiting.drain(..).chain(in_flight).collect();
        let mut seen = Vec::new();
        buffers.retain(|buffer| {
            let id = buffer.read().id;
            let first = !seen.contains(&id);
            seen.push(id);
            first
        });
        buffers
    }
}

/// What `buffer` asks a formatter of `language`, at its current epoch.
pub(crate) fn request_for(
    buffer: &Buffer,
    path: Option<PathBuf>,
    language: Arc<LanguageConfig>,
    line_ending: LineEnding,
    editor: &EditorConfig,
    root: PathBuf,
) -> FormatRequest {
    let text_width = language.editor.text_width.unwrap_or(editor.text_width);
    FormatRequest {
        buffer_id: buffer.id,
        epoch: buffer.history.mutation_epoch(),
        text: buffer.rope.clone(),
        path,
        root,
        language,
        indentation: buffer.indentation(editor),
        line_ending,
        text_width: usize::from(text_width),
    }
}

/// Puts `job` on `buffer`, replacing and cancelling any earlier one, and queues its request.
pub(crate) fn start(
    buffer: &SharedBuffer,
    mut guard: impl std::ops::DerefMut<Target = Buffer>,
    job: FormatJob,
    store: &BufferStore,
) {
    guard.format_job = Some(job);
    drop(guard);
    store.formatting.wait(buffer.clone());
}

/// Formats the buffer `editor` shows without saving it. The edit is one undo step that records
/// this window's selection, so undoing it here puts the selection back.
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
    let name = path.as_deref().map_or_else(|| "This buffer".to_owned(), file_name);
    if guard.format_job.as_ref().is_some_and(|job| matches!(job.purpose, Purpose::Save(_))) {
        return notify(format!("{name} is already being formatted to save it"));
    }
    let language = guard.language.as_ref().map(|state| Arc::clone(&state.config));
    let formatters = ctx.runtime().formatters().of(language.as_deref());
    let Some(language) = language.filter(|_| !formatters.is_empty()) else {
        return notify(format!("{name} has no formatter"));
    };
    let editor_config = &ctx.config().editor;
    let format = guard.format_config(editor_config);
    let root = ctx.root_of(path.as_deref());
    let request = request_for(&guard, path, language, guard.line_ending, editor_config, root);
    let job = FormatJob {
        request,
        formatters: formatters.iter().copied().collect(),
        sent: None,
        source_generation: guard.source_generation(),
        timeout: format.timeout,
        purpose: Purpose::Format {
            window: ctx.window_id(),
            selection: editor.document().selection().clone(),
        },
    };
    start(buffer, guard, job, &store);
}

/// Sends each waiting request to its formatter, as many as [`IN_FLIGHT_PER_FORMATTER`] allows,
/// and starts its timeout. The runner calls this once the edits it has are announced.
#[doc(hidden)]
pub fn send_requests(port: &Arc<dyn FormatPort>, ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    if !store.formatting.has_waiting() {
        return;
    }
    let mut held = Vec::new();
    for buffer in store.formatting.take_waiting() {
        let sending = {
            let mut guard = buffer.write();
            let Some(job) = guard.format_job.as_mut().filter(|job| job.sent.is_none()) else {
                continue;
            };
            let Some(&formatter) = job.formatters.front() else { continue };
            if store.formatting.in_flight(formatter) >= IN_FLIGHT_PER_FORMATTER {
                held.push(buffer.clone());
                continue;
            }
            let request = next_request();
            let cancelled = Arc::new(AtomicBool::new(false));
            job.sent = Some(Sent { request, cancelled: Arc::clone(&cancelled) });
            let ticket = Ticket {
                request,
                buffer_id: job.request.buffer_id,
                epoch: job.request.epoch,
                source_generation: job.source_generation,
            };
            (formatter, job.request.clone(), ticket, cancelled, job.timeout)
        };
        let (formatter, request, ticket, cancelled, timeout) = sending;
        store.formatting.start(ticket.request, formatter, buffer.clone());
        port.send_after(timeout, FormatMessage::timed_out(ticket));
        let reply = FormatReply { ticket, port: Some(Arc::clone(port)), cancelled };
        let contents = Mutex::new(Some((request, reply)));
        ctx.dispatch().dispatch_event::<FormatRequested>(Parcel { formatter, contents });
    }
    store.formatting.hold(held);
}

/// What became of a request, once nothing more will be tried.
enum Outcome {
    Formatted(FormatOutput),
    /// No formatter applies here.
    Unavailable(String),
    Failed(String),
}

/// Acts on an answer or a timeout: tries the next formatter, or applies the result and writes.
#[doc(hidden)]
pub fn receive(message: FormatMessage, ctx: &mut CtxMut<'_, Global>) {
    let FormatMessage { ticket, kind } = message;
    let store = Arc::clone(&ctx.buffers().0);
    let Some(buffer) = store.formatting.finish(ticket.request) else { return };
    let mut job = {
        let mut guard = buffer.write();
        let current = guard.format_job.as_ref().and_then(|job| job.sent.as_ref());
        if current.is_none_or(|sent| sent.request != ticket.request) {
            tracing::debug!(buffer = ticket.buffer_id, "a superseded format ended");
            return;
        }
        guard.format_job.take().expect("checked above")
    };
    job.sent = None;
    let formatter = job.formatters.pop_front().unwrap_or("the formatter");
    let outcome = match kind {
        MessageKind::TimedOut => {
            Outcome::Failed(format!("{formatter} timed out after {:?}", job.timeout))
        }
        MessageKind::Answered(Ok(output)) => Outcome::Formatted(output),
        MessageKind::Answered(Err(FormatError::Unavailable { reason })) => {
            if !job.formatters.is_empty() {
                buffer.write().format_job = Some(job);
                store.formatting.wait(buffer);
                return;
            }
            Outcome::Unavailable(format!("{formatter} does not apply: {reason}"))
        }
        MessageKind::Answered(Err(FormatError::Failed { message })) => {
            Outcome::Failed(format!("{formatter} failed: {message}"))
        }
    };
    debug_assert_eq!(ticket.epoch, job.request.epoch);
    debug_assert_eq!(ticket.source_generation, job.source_generation);
    let FormatJob { request, source_generation, purpose, .. } = job;
    match purpose {
        Purpose::Save(save) => {
            resolve_save(&buffer, request, source_generation, *save, formatter, outcome, ctx);
        }
        Purpose::Format { window, selection } => {
            let origin = (window, selection);
            resolve_format(&buffer, request, source_generation, origin, formatter, outcome, ctx);
        }
    }
}

fn resolve_save(
    buffer: &SharedBuffer,
    request: FormatRequest,
    source_generation: u64,
    save: SaveJob,
    formatter: &str,
    outcome: Outcome,
    ctx: &mut CtxMut<'_, Global>,
) {
    let dispatch = ctx.dispatch().clone();
    let name = request.path.as_deref().map_or_else(String::new, file_name);
    let guard = buffer.write();
    if guard.source_generation() != source_generation {
        drop(guard);
        tracing::debug!(file = name, "the buffer moved to another file while it was formatting");
        if save.destination.is_some() {
            save.after.failed(SaveBufferError::SourceChanged, &dispatch);
        } else {
            // The write's own check refuses a snapshot of the buffer's earlier file.
            write_unformatted(buffer, save, None, ctx);
        }
        return;
    }
    if guard.history.mutation_epoch() != request.epoch {
        drop(guard);
        let why = format!("it changed while {formatter} was formatting");
        return write_unformatted(buffer, save, Some(why), ctx);
    }
    let SaveJob { snapshot, format, line_ending, mut after, destination } = save;
    let formatted = match outcome {
        Outcome::Formatted(output) => match formatted(&request.text, output, line_ending) {
            Ok(text) => Some(text),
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
    let mut text = formatted.unwrap_or_else(|| request.text.clone());
    if let Some(cleanup) = cleanup::changes(&text, &format, line_ending) {
        Transaction::from(cleanup).apply(&mut text);
    }
    let changes = diff::changes(&request.text, &text);
    let changes = (!changes.is_empty()).then_some(changes);
    let languages = ctx.runtime().languages();
    match destination {
        None => {
            let mut guard = guard;
            if let Some(changes) = &changes {
                cleanup::commit(&mut guard, changes, request.epoch, languages);
            }
            drop(snapshot);
            let snapshot = Snapshot::take(&mut guard);
            let (pending, waiting) = take_pending(&mut guard);
            after.merge(pending);
            queue_write(buffer, guard, snapshot, dispatch, after, waiting);
        }
        Some(destination) => {
            drop(guard);
            drop(snapshot);
            let store = Arc::clone(&ctx.buffers().0);
            let finish = Finish::Apply { changes, epoch: request.epoch };
            match destination.write(&text, finish, &store, languages) {
                Ok(()) => after.succeeded(&dispatch),
                Err(err) => after.failed(err, &dispatch),
            }
        }
    }
}

fn resolve_format(
    buffer: &SharedBuffer,
    request: FormatRequest,
    source_generation: u64,
    (window, selection): (WindowId, Selection),
    formatter: &str,
    outcome: Outcome,
    ctx: &mut CtxMut<'_, Global>,
) {
    let name = request.path.as_deref().map_or_else(|| "This buffer".to_owned(), file_name);
    let notify = |message: String| {
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(message));
    };
    let mut guard = buffer.write();
    if guard.source_generation() != source_generation {
        tracing::debug!(file = name, "dropping a format: the buffer moved to another file");
        return;
    }
    if guard.history.mutation_epoch() != request.epoch {
        return notify(format!(
            "{name} not formatted: it changed while {formatter} was formatting"
        ));
    }
    let output = match outcome {
        Outcome::Formatted(output) => output,
        Outcome::Unavailable(why) | Outcome::Failed(why) => {
            return notify(format!("{name} not formatted: {why}"));
        }
    };
    let text = match formatted(&request.text, output, guard.line_ending) {
        Ok(text) => text,
        Err(why) => return notify(format!("{name} not formatted: {formatter} failed: {why}")),
    };
    let changes = diff::changes(&request.text, &text);
    if changes.is_empty() {
        return;
    }
    let after = selection.clone().map(&changes);
    let selections = RevisionSelections { window, before: selection, after };
    let languages = ctx.runtime().languages();
    if let Err(err) = guard.apply_in(&changes, request.epoch, selections, languages) {
        tracing::error!("Could not apply a format: {err}");
    }
}

/// Writes the text the save was asked for as it was, as a save without a formatter would, with
/// `why` it was not formatted.
fn write_unformatted<S: CtxScope>(
    buffer: &SharedBuffer,
    save: SaveJob,
    why: Option<String>,
    ctx: &mut CtxMut<'_, S>,
) {
    let dispatch = ctx.dispatch().clone();
    let SaveJob { snapshot, mut after, destination, .. } = save;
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
            let (pending, waiting) = take_pending(&mut guard);
            after.merge(pending);
            queue_write(buffer, guard, snapshot, dispatch, after, waiting);
        }
        Some(destination) => {
            let store = Arc::clone(&ctx.buffers().0);
            let text = snapshot.text.clone();
            let languages = ctx.runtime().languages();
            match destination.write(&text, Finish::Saved(snapshot), &store, languages) {
                Ok(()) => after.succeeded(&dispatch),
                Err(err) => after.failed(err, &dispatch),
            }
        }
    }
}

/// Writes `buffer`'s pending save, if any, unformatted, so what is asked of the buffer next
/// starts from it; drops a pending format asked for in a window.
pub(crate) fn flush_pending<S: CtxScope>(buffer: &SharedBuffer, ctx: &mut CtxMut<'_, S>) {
    flush(buffer, |_| true, ctx);
}

/// Writes `buffer`'s pending Save As, if any, so a save asked for after it goes to its new path.
pub(crate) fn flush_destination<S: CtxScope>(buffer: &SharedBuffer, ctx: &mut CtxMut<'_, S>) {
    flush(buffer, FormatJob::saves_to_destination, ctx);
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
    let formatter = job.formatters.front().copied().unwrap_or("the formatter");
    if let Purpose::Save(save) = job.purpose {
        let why = format!("it was saved again before {formatter} answered");
        write_unformatted(buffer, *save, Some(why), ctx);
    }
}

/// Writes every pending save unformatted, for the server to stop without losing what was asked
/// to be saved, and drops every pending format asked for in a window.
#[doc(hidden)]
pub fn flush_all(ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    for buffer in store.formatting.drain() {
        let job = buffer.write().format_job.take();
        if let Some(FormatJob { purpose: Purpose::Save(save), .. }) = job {
            write_unformatted(&buffer, *save, None, ctx);
        }
    }
}

/// `text` as `output` made it, with the line breaks a formatter writes as `line_ending`.
fn formatted(text: &Rope, output: FormatOutput, line_ending: LineEnding) -> Result<Rope, String> {
    let formatted = match output {
        FormatOutput::Unchanged => return Ok(text.clone()),
        FormatOutput::Text(formatted) => formatted,
        FormatOutput::Changes(changes) => {
            let mut formatted = text.clone();
            if changes.len() != text.len_chars()
                || !Transaction::from(changes).apply(&mut formatted)
            {
                return Err("its changes do not fit the text".to_owned());
            }
            formatted
        }
    };
    Ok(with_line_ending(formatted, line_ending))
}

/// `text` with each LF and CRLF written as `line_ending`. Other breaks stay, as does a text in
/// a file of CR line endings, which no formatter writes.
fn with_line_ending(text: Rope, line_ending: LineEnding) -> Rope {
    if line_ending == LineEnding::CR {
        return text;
    }
    let source = text.to_string();
    let mut out = String::with_capacity(source.len());
    let mut changed = false;
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        let found = match ch {
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
                LineEnding::Crlf
            }
            '\n' => LineEnding::LF,
            ch => {
                out.push(ch);
                continue;
            }
        };
        changed |= found != line_ending;
        out.push_str(line_ending.as_str());
    }
    if changed { Rope::from(out) } else { text }
}

/// The name to tell the user a file by.
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into())
}

#[cfg(test)]
mod tests;
