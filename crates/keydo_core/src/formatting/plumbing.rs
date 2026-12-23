//! What the runner and the builder use to run formatters; outside semver.

use std::sync::Arc;
use std::time::Duration;

use ahash::AHashMap;
use parking_lot::Mutex;

use super::DEFAULT_MAX_IN_FLIGHT;
use super::DuplicateSnafu;
use super::FormatError;
use super::FormatOutput;
use super::FormatRequestId;
use super::Formatters;
use super::FormattersError;
use super::Purpose;
use super::UnknownSnafu;
use super::jobs;
use super::jobs::Answered;
use super::on_demand;
use crate::buffer::BufferId;
use crate::buffer::save;
use crate::buffer::save::pending;
use crate::catalog::Catalog;
use crate::context::CtxMut;
use crate::context::Global;
use crate::syntax::config::LanguageConfig;

/// Where answers and timeouts go to reach the main loop. The runner provides it.
pub trait FormatPort: Send + Sync {
    /// Queues `message` behind what is already waiting.
    fn send(&self, message: FormatMessage);

    /// Queues `message` once `delay` has passed.
    fn send_after(&self, delay: Duration, message: FormatMessage);
}

/// An answer or a timeout, on its way to [`receive`].
pub struct FormatMessage {
    pub(crate) id: FormatRequestId,
    pub(crate) kind: MessageKind,
}

pub(crate) enum MessageKind {
    Answered(Result<FormatOutput, FormatError>),
    TimedOut,
}

impl FormatMessage {
    pub(crate) fn answered(id: FormatRequestId, result: Result<FormatOutput, FormatError>) -> Self {
        Self { id, kind: MessageKind::Answered(result) }
    }

    pub(crate) fn timed_out(id: FormatRequestId) -> Self {
        Self { id, kind: MessageKind::TimedOut }
    }
}

type DefaultFor = Box<dyn Fn(&LanguageConfig) -> bool + Send + Sync>;

pub(crate) struct Registered {
    name: Arc<str>,
    pub(crate) default_for: Option<DefaultFor>,
    pub(crate) max_in_flight: usize,
}

/// The formatters plugins registered, in the order they registered.
#[derive(Default)]
pub struct FormatterRegistry(Mutex<Vec<Registered>>);

impl FormatterRegistry {
    /// Adds the formatter `name`, returning its place for [`Self::edit`].
    pub(crate) fn register(&self, name: Arc<str>) -> usize {
        let mut registered = self.0.lock();
        registered.push(Registered {
            name,
            default_for: None,
            max_in_flight: DEFAULT_MAX_IN_FLIGHT,
        });
        registered.len() - 1
    }

    pub(crate) fn edit(&self, index: usize, edit: impl FnOnce(&mut Registered)) {
        edit(&mut self.0.lock()[index]);
    }

    /// Each language's formatters, in the order to try them.
    pub(crate) fn resolve(
        &self,
        languages: Option<&Catalog<LanguageConfig>>,
    ) -> Result<Formatters, FormattersError> {
        let registered = self.0.lock();
        let mut max_in_flight = AHashMap::new();
        for formatter in registered.iter() {
            let name = Arc::clone(&formatter.name);
            if max_in_flight.insert(name, formatter.max_in_flight).is_some() {
                return DuplicateSnafu { name: &*formatter.name }.fail();
            }
        }
        let mut by_language = AHashMap::new();
        for language in languages.into_iter().flat_map(Catalog::iter) {
            let names: Vec<Arc<str>> = match &language.formatters {
                Some(listed) => listed
                    .iter()
                    .map(|name| {
                        let found = registered.iter().find(|formatter| *formatter.name == **name);
                        found.map(|formatter| Arc::clone(&formatter.name)).ok_or_else(|| {
                            UnknownSnafu { language: language.name(), name: name.as_str() }.build()
                        })
                    })
                    .collect::<Result<_, _>>()?,
                None => registered
                    .iter()
                    .filter(|formatter| formatter.default_for.as_ref().is_some_and(|f| f(language)))
                    .map(|formatter| Arc::clone(&formatter.name))
                    .collect(),
            };
            if !names.is_empty() {
                by_language.insert(language.name().to_owned(), Arc::from(names));
            }
        }
        Ok(Formatters { by_language, max_in_flight })
    }
}

/// Sends each waiting request to its formatter, as many as its `max_in_flight` allows, and starts
/// its timeout. The runner calls this once the edits it has are announced.
pub fn send_requests(port: &Arc<dyn FormatPort>, ctx: &mut CtxMut<'_, Global>) {
    jobs::send_requests(port, ctx);
}

/// Acts on an answer or a timeout: tries the next formatter, or applies the result and writes.
pub fn receive(message: FormatMessage, ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    let Some(Answered { buffer, job, formatter, outcome }) = jobs::take_answer(message, &store)
    else {
        return;
    };
    let request = job.request;
    let source_generation = job.source_generation;
    match job.purpose {
        Purpose::Save(save) => {
            pending::resolve(&buffer, request, source_generation, *save, &formatter, outcome, ctx);
        }
        Purpose::Format(origin) => {
            let format = on_demand::Answer { request, source_generation, origin };
            on_demand::resolve(&buffer, format, &formatter, outcome, ctx);
        }
    }
}

/// Writes the pending saves of the buffers in `closed` unformatted at once, rather than when
/// their formatters answer, and cancels their other formats.
pub fn closed(closed: &[BufferId], ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    for buffer in store.formatting.buffers() {
        let id = buffer.read().id;
        if !closed.contains(&id) {
            continue;
        }
        let Some(job) = buffer.write().format_job.take() else { continue };
        let why = format!("it was closed before {} answered", job.formatter());
        if let Purpose::Save(save) = job.purpose {
            pending::write_unformatted(&buffer, *save, Some(why), ctx);
        }
    }
}

/// Writes every pending save unformatted and every queued save, for the server to stop without
/// losing what was asked to be saved, and cancels every other format. Writes on this thread,
/// before returning, since a stopping runtime drops worker tasks yet to start. Runs no save's
/// continuation: nothing would finish what it starts.
pub fn flush_all(ctx: &mut CtxMut<'_, Global>) {
    let store = Arc::clone(&ctx.buffers().0);
    for buffer in store.formatting.drain() {
        let job = buffer.write().format_job.take();
        if let Some(Purpose::Save(mut save)) = job.map(|job| job.purpose) {
            save.after.drop_continuations();
            pending::write_unformatted(&buffer, *save, None, ctx);
        }
    }
    for buffer in store.values() {
        let queued =
            buffer.write().queued_save.as_mut().map(|queued| queued.after.drop_continuations());
        if queued.is_some() {
            save::write_now(&buffer);
        }
    }
}
