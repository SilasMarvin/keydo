//! Format jobs: at most one per buffer, queued for its formatter, sent, and ended by an answer
//! or a timeout.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ahash::AHashMap;
use parking_lot::Mutex;
use tokio::sync::watch;

use super::Cancelled;
use super::FormatCancelled;
use super::FormatError;
use super::FormatOutput;
use super::FormatReply;
use super::FormatRequest;
use super::FormatRequestId;
use super::FormatRequested;
use super::Parcel;
use super::Purpose;
use super::plumbing::FormatMessage;
use super::plumbing::FormatPort;
use super::plumbing::MessageKind;
use crate::buffer::core::Buffer;
use crate::buffer::shared::BufferMut;
use crate::buffer::shared::SharedBuffer;
use crate::buffer::store::BufferStore;
use crate::config::EditorConfig;
use crate::context::CtxMut;
use crate::context::Global;
use crate::dispatch::DispatchBus;
use crate::line_ending::LineEnding;
use crate::syntax::config::LanguageConfig;

/// A buffer's pending format, kept on the buffer.
pub(crate) struct FormatJob {
    /// What each formatter is asked, but for the id each request gets as it is sent.
    pub(crate) request: FormatRequest,
    /// The formatters still to try, the one asked or to ask first.
    formatters: VecDeque<Arc<str>>,
    sent: Option<Sent>,
    /// The buffer's file when the job started.
    pub(crate) source_generation: u64,
    timeout: Duration,
    pub(crate) purpose: Purpose,
}

impl FormatJob {
    /// A job asking `formatters`, in order, to format `buffer` as `request` has it.
    pub(crate) fn new(
        buffer: &Buffer,
        request: FormatRequest,
        formatters: &[Arc<str>],
        timeout: Duration,
        purpose: Purpose,
    ) -> Self {
        Self {
            request,
            formatters: formatters.iter().cloned().collect(),
            sent: None,
            source_generation: buffer.source_generation(),
            timeout,
            purpose,
        }
    }

    /// The formatter asked, or to be asked next, to name to the user.
    pub(crate) fn formatter(&self) -> &str {
        self.formatters.front().map_or("the formatter", |name| name)
    }

    /// Why an answer to this job can no longer be applied to `buffer`, if it can't.
    pub(crate) fn staleness(&self, buffer: &Buffer) -> Option<Stale> {
        stale(&self.request, self.source_generation, buffer)
    }
}

/// Why a format's answer no longer applies.
pub(crate) enum Stale {
    /// The buffer holds another file now.
    Moved,
    /// The buffer was edited after the request.
    Edited,
}

pub(crate) fn stale(
    request: &FormatRequest,
    source_generation: u64,
    buffer: &Buffer,
) -> Option<Stale> {
    if buffer.source_generation() != source_generation {
        Some(Stale::Moved)
    } else if buffer.history.mutation_epoch() != request.epoch {
        Some(Stale::Edited)
    } else {
        None
    }
}

/// The request a formatter has. Dropping it frees its formatter's place for the next request,
/// and, unless the reply was sent, cancels it: the reply and the formatter's `on_cancel` hear of
/// it.
struct Sent {
    id: FormatRequestId,
    formatter: Arc<str>,
    cancelled: watch::Sender<bool>,
    /// Set by the reply as it sends, so an answer on its way is never cancelled.
    answered: Arc<AtomicBool>,
    requests: Weak<Requests>,
    dispatch: DispatchBus,
}

impl Drop for Sent {
    fn drop(&mut self) {
        if let Some(requests) = self.requests.upgrade() {
            // Dropped outside the queue's lock: it may be the last hold on a closed buffer.
            let freed = requests.finish(self.id);
            drop(freed);
        }
        if self.answered.load(Ordering::Acquire) {
            return;
        }
        self.cancelled.send_replace(true);
        let cancelled = Cancelled { formatter: Arc::clone(&self.formatter), id: self.id };
        self.dispatch.dispatch_event::<FormatCancelled>(cancelled);
    }
}

/// The requests waiting their turn, and those a formatter has. Each holds its buffer, so a job
/// whose buffer closed still ends.
///
/// Lock order: a buffer, then this; nothing here takes a buffer's lock.
#[derive(Default)]
pub(crate) struct Requests(Mutex<Queue>);

#[derive(Default)]
struct Queue {
    waiting: VecDeque<SharedBuffer>,
    in_flight: AHashMap<FormatRequestId, InFlight>,
}

struct InFlight {
    formatter: Arc<str>,
    buffer: SharedBuffer,
}

impl Requests {
    pub(crate) fn wait(&self, buffer: SharedBuffer) {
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
        self.0.lock().in_flight.values().filter(|sent| &*sent.formatter == formatter).count()
    }

    fn start(&self, id: FormatRequestId, formatter: Arc<str>, buffer: SharedBuffer) {
        self.0.lock().in_flight.insert(id, InFlight { formatter, buffer });
    }

    /// Frees `id`'s place, returning its buffer the first time only.
    fn finish(&self, id: FormatRequestId) -> Option<SharedBuffer> {
        let finished = self.0.lock().in_flight.remove(&id);
        finished.map(|sent| sent.buffer)
    }

    /// Every buffer with a request waiting or in flight.
    pub(crate) fn buffers(&self) -> Vec<SharedBuffer> {
        let queue = self.0.lock();
        let in_flight = queue.in_flight.values().map(|sent| sent.buffer.clone());
        queue.waiting.iter().cloned().chain(in_flight).collect()
    }

    /// Takes every buffer with a request waiting or in flight.
    pub(crate) fn drain(&self) -> Vec<SharedBuffer> {
        let mut queue = self.0.lock();
        let Queue { waiting, in_flight } = &mut *queue;
        let in_flight = in_flight.drain().map(|(_, sent)| sent.buffer);
        waiting.drain(..).chain(in_flight).collect()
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
        id: FormatRequestId::UNSENT,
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

/// Puts `job` on `buffer`, cancelling any earlier one, and queues its request.
pub(crate) fn start(
    buffer: &SharedBuffer,
    mut guard: BufferMut<'_>,
    job: FormatJob,
    requests: &Requests,
) {
    let replaced = guard.format_job.replace(job);
    drop(guard);
    drop(replaced);
    requests.wait(buffer.clone());
}

/// Sends each waiting request to its formatter, as many as its `max_in_flight` allows, and starts
/// its timeout.
pub(crate) fn send_requests(port: &Arc<dyn FormatPort>, ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    let requests = &store.formatting;
    if !requests.has_waiting() {
        return;
    }
    let dispatch = ctx.dispatch().clone();
    let formatters = ctx.runtime().formatters();
    let mut held = Vec::new();
    for buffer in requests.take_waiting() {
        let sending = {
            let mut guard = buffer.write();
            let Some(job) = guard.format_job.as_mut().filter(|job| job.sent.is_none()) else {
                continue;
            };
            let Some(formatter) = job.formatters.front().cloned() else { continue };
            if requests.in_flight(&formatter) >= formatters.max_in_flight(&formatter) {
                held.push(buffer.clone());
                continue;
            }
            let id = FormatRequestId::next();
            let (cancel, cancelled) = watch::channel(false);
            let answered = Arc::new(AtomicBool::new(false));
            job.sent = Some(Sent {
                id,
                formatter: Arc::clone(&formatter),
                cancelled: cancel,
                answered: Arc::clone(&answered),
                requests: Arc::downgrade(requests),
                dispatch: dispatch.clone(),
            });
            requests.start(id, Arc::clone(&formatter), buffer.clone());
            let request = FormatRequest { id, ..job.request.clone() };
            (formatter, request, cancelled, answered, job.timeout)
        };
        let (formatter, request, cancelled, answered, timeout) = sending;
        port.send_after(timeout, FormatMessage::timed_out(request.id));
        let port = Some(Arc::clone(port));
        let reply = FormatReply { id: request.id, port, cancelled, answered };
        let contents = Arc::new(Mutex::new(Some((request, reply))));
        dispatch.dispatch_event::<FormatRequested>(Parcel { formatter, contents });
    }
    requests.hold(held);
}

/// What became of a request, once nothing more will be tried.
pub(crate) enum Outcome {
    Formatted(FormatOutput),
    /// No formatter applies here.
    Unavailable(String),
    Failed(String),
}

/// A job whose request ended, taken off its buffer.
pub(crate) struct Answered {
    pub(crate) buffer: SharedBuffer,
    pub(crate) job: FormatJob,
    /// The formatter that ended it.
    pub(crate) formatter: Arc<str>,
    pub(crate) outcome: Outcome,
}

/// Takes the job `message` ends, unless it was cancelled or its answer is a fallback to the next
/// formatter, which this queues.
pub(crate) fn take_answer(message: FormatMessage, store: &BufferStore) -> Option<Answered> {
    let FormatMessage { id, kind } = message;
    let buffer = store.formatting.finish(id)?;
    let mut job = {
        let mut guard = buffer.write();
        let current = guard.format_job.as_ref().and_then(|job| job.sent.as_ref());
        if current.is_none_or(|sent| sent.id != id) {
            tracing::debug!(buffer = guard.id, "a cancelled format ended");
            return None;
        }
        guard.format_job.take().expect("checked above")
    };
    // Cancelled here only if it timed out with no answer on its way.
    drop(job.sent.take());
    let formatter = job.formatters.pop_front().expect("a sent job has its formatter");
    let outcome = match kind {
        MessageKind::TimedOut => {
            Outcome::Failed(format!("{formatter} timed out after {:?}", job.timeout))
        }
        MessageKind::Answered(answer) => match answer {
            Ok(output) => Outcome::Formatted(output),
            Err(FormatError::Unavailable { reason }) if !job.formatters.is_empty() => {
                tracing::debug!(%formatter, "trying the next formatter: {reason}");
                buffer.write().format_job = Some(job);
                store.formatting.wait(buffer);
                return None;
            }
            Err(FormatError::Unavailable { reason }) => {
                Outcome::Unavailable(format!("{formatter} does not apply: {reason}"))
            }
            Err(FormatError::Failed { message }) => {
                Outcome::Failed(format!("{formatter} failed: {message}"))
            }
        },
    };
    Some(Answered { buffer, job, formatter, outcome })
}
