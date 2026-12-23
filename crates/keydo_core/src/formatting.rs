//! Formatters: what plugins register to turn a buffer's text into formatted text, and how core
//! runs them before a save or when asked.
//!
//! A plugin registers a formatter by name with [`PluginRegistrar::register_formatter`]; a
//! language lists the names to try in [`LanguageConfig::formatters`]. Core owns everything else:
//! which formatter runs, the timeout, whether the answer is still current, the diff that keeps
//! cursors and marks on their text, and applying the result as one undo step.
//!
//! **Guarantees** (enforced in `jobs` and the runner):
//!
//! - A handler gets each request after every edit to the text it carries has been announced, so a
//!   plugin tracking the buffer through `BufferEdited` has seen that text.
//! - A result is applied only while the buffer is at the [`FormatRequest::epoch`] and file it was
//!   asked for. Otherwise it is dropped, and a save writes the text as it was when asked for.
//! - Every request ends exactly once: by its answer, or by being cancelled when it times out, the
//!   buffer is saved or formatted again, or the buffer closes or reloads. A [`FormatReply`] dropped
//!   unsent answers `Failed`. A cancelled request no longer counts against its formatter's
//!   [`max_in_flight`](FormatterRegistration::max_in_flight).
//!
//! [`LanguageConfig::formatters`]: crate::syntax::config::LanguageConfig::formatters

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ahash::AHashMap;
use parking_lot::Mutex;
use ropey::Rope;
use snafu::Snafu;
use tokio::sync::watch;

use crate::buffer::BufferId;
use crate::buffer::save::pending::SaveJob;
use crate::context::CtxMut;
use crate::context::Global;
use crate::event::Event;
use crate::indent::Indentation;
use crate::line_ending;
use crate::line_ending::LineEnding;
use crate::plugin::Plugin;
use crate::plugin::registrar::PluginRegistrar;
use crate::syntax::config::LanguageConfig;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

pub(crate) mod jobs;
mod on_demand;
#[doc(hidden)]
pub mod plumbing;

pub use on_demand::request_format;
use plumbing::FormatMessage;
use plumbing::FormatPort;

/// How many requests a formatter has in flight unless it says otherwise.
const DEFAULT_MAX_IN_FLIGHT: usize = 4;

/// Names one request to a formatter, as [`FormatterRegistration::on_cancel`] is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FormatRequestId(u64);

impl FormatRequestId {
    /// The id a request carries until it is sent, when it gets its own.
    pub(crate) const UNSENT: Self = Self(0);

    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The text to format and what a formatter needs to know about it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FormatRequest {
    /// This request; a fallback to the next formatter is a request of its own.
    pub id: FormatRequestId,
    /// The buffer to format.
    pub buffer_id: BufferId,
    /// The buffer version `text` is.
    pub epoch: u64,
    /// The buffer's whole text at `epoch`, to format.
    pub text: Rope,
    /// The file the text is saved to; `None` for a buffer with no file.
    pub path: Option<PathBuf>,
    /// The working directory for a command: the nearest ancestor of `path` holding a `.git`,
    /// `.svn`, `.jj` or `.keydo`, else the file's own directory; for a buffer with no file, the
    /// directory keydo started in.
    pub root: PathBuf,
    /// The language of `path`, whose `formatters` named this one.
    pub language: Arc<LanguageConfig>,
    /// The indentation the file uses, for a formatter that takes it as an option.
    pub indentation: Indentation,
    /// The line break the file is written with. Breaks the formatter writes are written as this
    /// whatever it outputs, so it need not match.
    pub line_ending: LineEnding,
    /// The column to wrap at, from the language or the editor.
    pub text_width: usize,
}

/// What a formatter made of [`FormatRequest::text`]. Core diffs it against that text whatever
/// the shape, so cursors and marks stay on their text either way.
#[derive(Debug, Clone)]
pub enum FormatOutput {
    /// The text is formatted already.
    Unchanged,
    /// The whole formatted text.
    Text(Rope),
    /// Changes measured on [`FormatRequest::text`].
    Changes(ChangeSet),
}

impl FormatOutput {
    /// The changes that make `text` formatted. The line breaks the formatter wrote are written as
    /// `line_ending`; those it left alone stay as they are.
    pub(crate) fn changes(self, text: &Rope, line_ending: LineEnding) -> Result<ChangeSet, String> {
        let formatted = match self {
            Self::Unchanged => return Ok(ChangeSet::new(text.slice(..))),
            Self::Text(formatted) => formatted,
            Self::Changes(changes) => {
                let mut formatted = text.clone();
                if changes.len() != text.len_chars()
                    || !Transaction::from(changes).apply(&mut formatted)
                {
                    return Err("its changes do not fit the text".to_owned());
                }
                formatted
            }
        };
        Ok(line_ending::changes_keeping_line_endings(text, &formatted, line_ending))
    }
}

/// Why a formatter gave no output.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum FormatError {
    /// This formatter does not apply here, so the language's next one is tried.
    #[snafu(display("{reason}"))]
    #[non_exhaustive]
    Unavailable { reason: String },
    /// The formatter ran and failed. No other is tried, so another tool's style is never applied
    /// in its place.
    #[snafu(display("{message}"))]
    #[non_exhaustive]
    Failed { message: String },
}

impl FormatError {
    /// This formatter does not apply, for `reason`; the language's next formatter is tried.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable { reason: reason.into() }
    }

    /// The formatter ran and failed with `message`, which the user is shown.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed { message: message.into() }
    }
}

/// The one answer to a [`FormatRequest`], to send from anywhere, on or off the main loop.
///
/// Dropping it unsent answers `Failed`, so a lost reply cannot hold up a save. An answer is
/// queued behind input already waiting, then checked against the buffer.
pub struct FormatReply {
    pub(crate) id: FormatRequestId,
    /// `None` once the answer is sent.
    pub(crate) port: Option<Arc<dyn FormatPort>>,
    pub(crate) cancelled: watch::Receiver<bool>,
    /// Set as the answer is sent, before it reaches the main loop.
    pub(crate) answered: Arc<AtomicBool>,
}

impl FormatReply {
    /// Answers the request. An answer for a request that was cancelled, or for text the buffer
    /// has moved past, is ignored.
    pub fn send(mut self, result: Result<FormatOutput, FormatError>) {
        self.answer(result);
    }

    /// True once nothing waits for the answer: see [`Self::cancelled`].
    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    /// Resolves once nothing waits for the answer: the request timed out, a newer save or format
    /// of the buffer replaced it, or the buffer closed, reloaded or the editor stopped.
    ///
    /// For a formatter whose work runs in a task, such as a child process, to select on and stop
    /// that work. A formatter whose work lives in its own state on the main loop, such as a
    /// language server request, stops it in [`FormatterRegistration::on_cancel`] instead.
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut cancelled = self.cancelled.clone();
        async move {
            // An error means the request ended, answered or dropped: nothing waits either way.
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        }
    }

    fn answer(&mut self, result: Result<FormatOutput, FormatError>) {
        if let Some(port) = self.port.take() {
            self.answered.store(true, Ordering::Release);
            port.send(FormatMessage::answered(self.id, result));
        }
    }
}

impl Drop for FormatReply {
    fn drop(&mut self) {
        self.answer(Err(FormatError::failed("it gave no answer")));
    }
}

impl fmt::Debug for FormatReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormatReply")
            .field("id", &self.id)
            .field("sent", &self.port.is_none())
            .finish_non_exhaustive()
    }
}

/// What a buffer's pending format is for.
pub(crate) enum Purpose {
    Save(Box<SaveJob>),
    /// Asked for in a window, without saving.
    Format(on_demand::Origin),
}

/// The request a formatter's handler is given, taken by the one registered under `formatter`.
pub(crate) struct Parcel {
    pub(crate) formatter: Arc<str>,
    pub(crate) contents: Arc<Mutex<Option<(FormatRequest, FormatReply)>>>,
}

/// Asks the formatter the parcel names. Global, so no queued action can overtake it.
pub(crate) struct FormatRequested;

impl Event for FormatRequested {
    type Payload = Parcel;
    type Scope = Global;
}

/// The request the formatter `formatter` is to stop.
pub(crate) struct Cancelled {
    pub(crate) formatter: Arc<str>,
    pub(crate) id: FormatRequestId,
}

/// Tells a formatter a request of its no longer matters. Global, as [`FormatRequested`] is.
pub(crate) struct FormatCancelled;

impl Event for FormatCancelled {
    type Payload = Cancelled;
    type Scope = Global;
}

/// A formatter just registered, to set its options.
pub struct FormatterRegistration<'r, 'a, P> {
    registrar: &'r mut PluginRegistrar<'a, P>,
    name: Arc<str>,
    index: usize,
}

impl<P: Plugin> FormatterRegistration<'_, '_, P> {
    /// Formats every language `applies` accepts whose `formatters` is `None`. Of several
    /// defaults for one language, the first registered is tried first.
    pub fn default_for(
        self,
        applies: impl Fn(&LanguageConfig) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.registrar.formatters().edit(self.index, |formatter| {
            formatter.default_for = Some(Box::new(applies));
        });
        self
    }

    /// How many requests the formatter is sent at once, 4 unless set here and never fewer than
    /// one; the rest wait their turn, untimed.
    pub fn max_in_flight(self, max: usize) -> Self {
        self.registrar.formatters().edit(self.index, |formatter| {
            formatter.max_in_flight = max.max(1);
        });
        self
    }

    /// Calls `handler` on the main loop with a request's id when it is cancelled, as
    /// [`FormatReply::cancelled`] describes, so a formatter whose work lives in its own state can
    /// stop it there. The request's reply may still be sent; the answer is ignored. A request
    /// whose reply was sent is not cancelled, even if the answer has yet to reach the main loop.
    /// Each call adds a handler; all of them run.
    pub fn on_cancel(
        self,
        handler: impl Fn(&mut P, FormatRequestId, &mut CtxMut<'_, Global>) + Send + Sync + 'static,
    ) -> Self {
        let name = Arc::clone(&self.name);
        self.registrar.on::<FormatCancelled>().call(move |plugin, cancelled, ctx| {
            if cancelled.formatter == name {
                handler(plugin, cancelled.id, ctx);
            }
            Ok(())
        });
        self
    }
}

/// Why the editor's formatters do not fit together, found when the editor is built.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum FormattersError {
    /// A language lists a formatter no plugin registers.
    #[snafu(display(
        "The language {language:?} lists the formatter {name:?}, which no plugin registers"
    ))]
    #[non_exhaustive]
    Unknown { language: String, name: String },

    /// Two registrations, from one plugin or two, use one name.
    #[snafu(display("Two plugins register a formatter named {name:?}"))]
    #[non_exhaustive]
    Duplicate { name: String },
}

/// Each language's formatters, in the order to try them, and how many requests each takes at
/// once, as the editor was built.
#[derive(Debug, Default)]
pub(crate) struct Formatters {
    by_language: AHashMap<String, Arc<[Arc<str>]>>,
    max_in_flight: AHashMap<Arc<str>, usize>,
}

impl Formatters {
    /// `language`'s formatters; empty when it has none.
    pub(crate) fn of(&self, language: Option<&LanguageConfig>) -> Arc<[Arc<str>]> {
        language
            .and_then(|language| self.by_language.get(language.name()))
            .map_or_else(|| Arc::from([]), Arc::clone)
    }

    pub(crate) fn max_in_flight(&self, formatter: &str) -> usize {
        self.max_in_flight.get(formatter).copied().unwrap_or(DEFAULT_MAX_IN_FLIGHT)
    }
}

impl<'a, P: Plugin> PluginRegistrar<'a, P> {
    /// Registers `handler` as the formatter `name`, for languages to list in their
    /// [`formatters`](LanguageConfig::formatters).
    ///
    /// The handler answers through the [`FormatReply`], at once or later from another task; it
    /// must not block the main loop on a slow tool. An answer for text the buffer has moved past
    /// is dropped, so a handler need not check.
    pub fn register_formatter(
        &mut self,
        name: impl Into<Arc<str>>,
        handler: impl Fn(&mut P, FormatRequest, FormatReply, &mut CtxMut<'_, Global>)
        + Send
        + Sync
        + 'static,
    ) -> FormatterRegistration<'_, 'a, P> {
        let name: Arc<str> = name.into();
        let wanted = Arc::clone(&name);
        self.on::<FormatRequested>().call(move |plugin, parcel, ctx| {
            if parcel.formatter != wanted {
                return Ok(());
            }
            if let Some((request, reply)) = parcel.contents.lock().take() {
                handler(plugin, request, reply, ctx);
            }
            Ok(())
        });
        let index = self.formatters().register(Arc::clone(&name));
        FormatterRegistration { registrar: self, name, index }
    }
}

#[cfg(test)]
mod tests;
