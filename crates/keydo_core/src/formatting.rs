//! Formatters: what plugins register to turn a buffer's text into formatted text, and how core
//! runs them before a save or when asked.
//!
//! A plugin registers a formatter by name with [`PluginRegistrar::register_formatter`]; a
//! language lists the names to try in [`LanguageConfig::formatters`]. Core owns everything else:
//! which formatter runs, the timeout, whether the answer is still current, the diff that keeps
//! cursors and marks on their text, and applying the result as one undo step.
//!
//! **Guarantees** (enforced in [`jobs`] and the runner):
//!
//! - A handler gets each request after every edit to the text it carries has been announced, so a
//!   plugin tracking the buffer through `BufferEdited` has seen that text.
//! - A result is applied only while the buffer is at the [`FormatRequest::epoch`] and file it was
//!   asked for. Otherwise it is dropped, and a save writes the text as it was when asked for.
//! - Every request ends exactly once: by its answer, by timing out, or as `Failed` when its
//!   [`FormatReply`] is dropped unsent. A new save or format of the buffer cancels it.
//!
//! [`LanguageConfig::formatters`]: crate::syntax::config::LanguageConfig::formatters

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ahash::AHashMap;
use parking_lot::Mutex;
use ropey::Rope;
use snafu::Snafu;

use crate::buffer::BufferId;
use crate::catalog::Catalog;
use crate::context::CtxMut;
use crate::context::Global;
use crate::event::Event;
use crate::indent::Indentation;
use crate::line_ending::LineEnding;
use crate::plugin::Plugin;
use crate::plugin::registrar::PluginRegistrar;
use crate::syntax::config::LanguageConfig;
use crate::transaction::ChangeSet;

pub(crate) mod jobs;

pub use jobs::flush_all;
pub use jobs::receive;
pub use jobs::request_format;
pub use jobs::send_requests;

/// How many requests one formatter has in flight at once; the rest wait their turn, untimed.
#[doc(hidden)]
pub const IN_FLIGHT_PER_FORMATTER: usize = 4;

/// The text to format and what a formatter needs to know about it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FormatRequest {
    pub buffer_id: BufferId,
    /// The buffer version `text` is.
    pub epoch: u64,
    pub text: Rope,
    /// The file the text is saved to; `None` for a buffer with no file.
    pub path: Option<PathBuf>,
    /// The file's workspace root, or the directory keydo started in: the working directory for a
    /// command.
    pub root: PathBuf,
    /// The language of `path`, whose `formatters` named this one.
    pub language: Arc<LanguageConfig>,
    pub indentation: Indentation,
    pub line_ending: LineEnding,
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
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable { reason: reason.into() }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed { message: message.into() }
    }
}

/// The one answer to a [`FormatRequest`], to send from anywhere, on or off the main loop.
///
/// Dropping it unsent answers `Failed`, so a lost reply cannot hold up a save. An answer is
/// queued behind input already waiting, then checked against the buffer.
pub struct FormatReply {
    ticket: jobs::Ticket,
    /// `None` once the answer is sent.
    port: Option<Arc<dyn FormatPort>>,
    cancelled: Arc<AtomicBool>,
}

impl FormatReply {
    pub fn send(mut self, result: Result<FormatOutput, FormatError>) {
        self.answer(result);
    }

    /// True once nothing waits for the answer: the request timed out, or a newer save or format
    /// of the buffer replaced it. A formatter can stop its work, or tell a server to.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn answer(&mut self, result: Result<FormatOutput, FormatError>) {
        if let Some(port) = self.port.take() {
            port.send(FormatMessage::answered(self.ticket, result));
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
            .field("ticket", &self.ticket)
            .field("sent", &self.port.is_none())
            .finish_non_exhaustive()
    }
}

/// Where answers and timeouts go to reach the main loop. The runner provides it.
#[doc(hidden)]
pub trait FormatPort: Send + Sync {
    /// Queues `message` behind what is already waiting.
    fn send(&self, message: FormatMessage);

    /// Queues `message` once `delay` has passed.
    fn send_after(&self, delay: Duration, message: FormatMessage);
}

/// An answer or a timeout, on its way to [`receive`].
#[doc(hidden)]
pub struct FormatMessage {
    ticket: jobs::Ticket,
    kind: MessageKind,
}

enum MessageKind {
    Answered(Result<FormatOutput, FormatError>),
    TimedOut,
}

impl FormatMessage {
    fn answered(ticket: jobs::Ticket, result: Result<FormatOutput, FormatError>) -> Self {
        Self { ticket, kind: MessageKind::Answered(result) }
    }

    fn timed_out(ticket: jobs::Ticket) -> Self {
        Self { ticket, kind: MessageKind::TimedOut }
    }

    /// Whether this is a timeout rather than an answer.
    pub fn is_timeout(&self) -> bool {
        matches!(self.kind, MessageKind::TimedOut)
    }
}

/// The request a formatter's handler is given, taken by the one registered under `formatter`.
pub(crate) struct Parcel {
    formatter: &'static str,
    contents: Mutex<Option<(FormatRequest, FormatReply)>>,
}

/// Asks the formatter the parcel names. Global, so no queued action can overtake it.
pub(crate) struct FormatRequested;

impl Event for FormatRequested {
    type Payload = Parcel;
    type Scope = Global;
}

type DefaultFor = Box<dyn Fn(&LanguageConfig) -> bool + Send + Sync>;

struct Registered {
    name: &'static str,
    default_for: Option<DefaultFor>,
}

/// The formatters plugins registered, in the order they registered.
#[doc(hidden)]
#[derive(Default)]
pub struct FormatterRegistry(Mutex<Vec<Registered>>);

/// A formatter just registered, to make it a default.
pub struct FormatterRegistration {
    registry: Arc<FormatterRegistry>,
    index: usize,
}

impl FormatterRegistration {
    /// Formats every language `applies` accepts whose `formatters` is `None`. Of several
    /// defaults for one language, the first registered is tried first.
    pub fn default_for(self, applies: impl Fn(&LanguageConfig) -> bool + Send + Sync + 'static) {
        self.registry.0.lock()[self.index].default_for = Some(Box::new(applies));
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum FormattersError {
    #[snafu(display(
        "The language {language:?} lists the formatter {name:?}, which no plugin registers"
    ))]
    #[non_exhaustive]
    Unknown { language: String, name: String },

    #[snafu(display("Two plugins register a formatter named {name:?}"))]
    #[non_exhaustive]
    Duplicate { name: String },
}

impl FormatterRegistry {
    fn register(self: &Arc<Self>, name: &'static str) -> FormatterRegistration {
        let mut registered = self.0.lock();
        registered.push(Registered { name, default_for: None });
        FormatterRegistration { registry: Arc::clone(self), index: registered.len() - 1 }
    }

    /// Each language's formatters, in the order to try them.
    pub fn resolve(
        &self,
        languages: Option<&Catalog<LanguageConfig>>,
    ) -> Result<Formatters, FormattersError> {
        let registered = self.0.lock();
        for (index, formatter) in registered.iter().enumerate() {
            if registered[..index].iter().any(|earlier| earlier.name == formatter.name) {
                return DuplicateSnafu { name: formatter.name }.fail();
            }
        }
        let mut by_language = AHashMap::new();
        for language in languages.into_iter().flat_map(Catalog::iter) {
            let names: Vec<&'static str> = match &language.formatters {
                Some(listed) => listed
                    .iter()
                    .map(|name| {
                        let found = registered.iter().find(|formatter| formatter.name == name);
                        found.map(|formatter| formatter.name).ok_or_else(|| {
                            UnknownSnafu { language: language.name(), name: name.as_str() }.build()
                        })
                    })
                    .collect::<Result<_, _>>()?,
                None => registered
                    .iter()
                    .filter(|formatter| formatter.default_for.as_ref().is_some_and(|f| f(language)))
                    .map(|formatter| formatter.name)
                    .collect(),
            };
            if !names.is_empty() {
                by_language.insert(language.name().to_owned(), Arc::from(names));
            }
        }
        Ok(Formatters(by_language))
    }
}

/// Each language's formatters, in the order to try them, as the editor was built.
#[doc(hidden)]
#[derive(Debug, Default)]
pub struct Formatters(AHashMap<String, Arc<[&'static str]>>);

impl Formatters {
    /// `language`'s formatters; empty when it has none.
    pub fn of(&self, language: Option<&LanguageConfig>) -> Arc<[&'static str]> {
        language
            .and_then(|language| self.0.get(language.name()))
            .map_or_else(|| Arc::from([]), Arc::clone)
    }
}

impl<P: Plugin> PluginRegistrar<'_, P> {
    /// Registers `handler` as the formatter `name`, for languages to list in their
    /// [`formatters`](LanguageConfig::formatters).
    ///
    /// The handler answers through the [`FormatReply`], at once or later from another task; it
    /// must not block the main loop on a slow tool. An answer for text the buffer has moved past
    /// is dropped, so a handler need not check.
    pub fn register_formatter(
        &mut self,
        name: &'static str,
        handler: impl Fn(&mut P, FormatRequest, FormatReply, &mut CtxMut<'_, Global>)
        + Send
        + Sync
        + 'static,
    ) -> FormatterRegistration {
        self.on::<FormatRequested>().call(move |plugin, parcel, ctx| {
            if parcel.formatter != name {
                return Ok(());
            }
            if let Some((request, reply)) = parcel.contents.lock().take() {
                handler(plugin, request, reply, ctx);
            }
            Ok(())
        });
        self.formatters().register(name)
    }
}

#[cfg(test)]
mod tests;
