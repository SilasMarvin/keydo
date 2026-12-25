//! Formatting a buffer with a formatter a plugin registers, before a save or on demand.
//!
//! A plugin implements [`Formatter`] and registers names for it with
//! [`PluginRegistrar::register_formatter`](crate::plugin::registrar::PluginRegistrar::register_formatter),
//! and a language names one in `editor.format.formatter`. Core sends the `Formatter` the text with
//! a [`FormatReply`], and applies the answer as one undo step only if the buffer has not changed
//! since it was asked.

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ropey::Rope;
use tokio::sync::oneshot;

use crate::buffer::BufferId;
use crate::buffer::core::Buffer;
use crate::buffer::disk::QueuedSave;
use crate::buffer::disk::Snapshot;
use crate::buffer::save;
use crate::buffer::save::AfterSave;
use crate::buffer::save::cleanup;
use crate::buffer::shared::SharedBuffer;
use crate::config::EditorConfig;
use crate::config::FormatConfig;
use crate::context::CtxMut;
use crate::context::Global;
use crate::context::Windowed;
use crate::diff;
use crate::dispatch::DispatchBus;
use crate::indent::Indentation;
use crate::line_ending::LineEnding;
use crate::line_ending::normalize_line_endings;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::plugin::Plugin;
use crate::provider::Formatters;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;
use crate::tui::widget::editor::Editor;
use crate::tui::widget::editor::movement::PreparedEdit;
use crate::window::WindowId;

/// The text to format, as it stood when asked.
#[derive(Debug)]
#[non_exhaustive]
pub struct FormatRequest {
    /// The name the language asked for, one of those the plugin registered.
    pub formatter: Arc<str>,
    /// The buffer to format.
    pub buffer_id: BufferId,
    /// The buffer's mutation epoch, as [`BufferEdited`](crate::buffer::events::BufferEdited)
    /// announced it.
    pub version: u64,
    /// The buffer's text at `version`.
    pub text: Rope,
    /// The buffer's file; `None` for a buffer with no file.
    pub path: Option<PathBuf>,
    /// How the buffer indents.
    pub indentation: Indentation,
    /// The buffer's line ending, which core puts back on the answer.
    pub line_ending: LineEnding,
}

#[cfg(any(test, feature = "test-support"))]
impl FormatRequest {
    /// A request for `formatter` to format `text`, buffer `buffer_id` at `version`, with no path;
    /// what a test hands a [`Formatter`].
    pub fn new(
        formatter: &str,
        buffer_id: BufferId,
        version: u64,
        text: Rope,
        indentation: Indentation,
        line_ending: LineEnding,
    ) -> Self {
        let formatter = formatter.into();
        Self { formatter, buffer_id, version, text, path: None, indentation, line_ending }
    }
}

/// A plugin that formats text, for the names it registers with
/// [`PluginRegistrar::register_formatter`](crate::plugin::registrar::PluginRegistrar::register_formatter).
pub trait Formatter: Plugin {
    /// Runs on the main loop and must not block: send the work elsewhere and answer through
    /// `reply`.
    fn format(&mut self, request: FormatRequest, reply: FormatReply, ctx: &mut CtxMut<'_, Global>);
}

/// Answers one [`FormatRequest`]. Sendable from any thread. Dropping it unsent fails the format.
#[derive(Debug)]
pub struct FormatReply {
    answer: oneshot::Sender<Result<Rope, String>>,
}

impl FormatReply {
    /// A reply and where its answer lands, for a test that calls a [`Formatter`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn channel() -> (Self, oneshot::Receiver<Result<Rope, String>>) {
        let (answer, answered) = oneshot::channel();
        (Self { answer }, answered)
    }

    /// Answers with the whole formatted text, in any line ending.
    pub fn formatted(self, text: Rope) {
        let _ = self.answer.send(Ok(text));
    }

    /// Answers that the text could not be formatted, and why, as a sentence for the user.
    pub fn failed(self, reason: impl Into<String>) {
        let _ = self.answer.send(Err(reason.into()));
    }
}

/// Formats `buffer` in the context's window, without saving, as an edit made there.
///
/// Tells the user, and does nothing, when its language names no formatter. A result that fails,
/// or finds the text changed or the window showing something else, is only reported.
pub fn request_format<S: Windowed>(buffer: &SharedBuffer, ctx: &CtxMut<'_, S>) {
    let guard = buffer.read();
    let Some(formatter) = formatter_of(&guard) else {
        let name = guard.source.display_name(ctx.cwd());
        let notice = match guard.language {
            Some(_) => {
                format!("{name} not formatted. Its language sets no `editor.format.formatter`")
            }
            None => format!("{name} not formatted. It has no language"),
        };
        let notice = Notification::warning(notice);
        return ctx.dispatch().dispatch_event::<UserNotification>(notice);
    };
    let editor = &ctx.config().editor;
    let config = FormatConfig {
        trim_trailing_whitespace: false,
        insert_final_newline: false,
        ..guard.format_config(editor)
    };
    let target = Target::Window(ctx.window_id());
    start(buffer, &guard, formatter, config, target, editor, ctx.dispatch());
}

/// What a format is for.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// The save waiting on the format with this ticket.
    Save(u64),
    /// The window to apply the format in, as an edit made there.
    Window(WindowId),
}

/// Waits for the formatter's answer, then turns it into changes to `text`, off the main loop.
async fn wait(
    answer: oneshot::Receiver<Result<Rope, String>>,
    formatter: &str,
    text: Rope,
    line_ending: LineEnding,
    config: FormatConfig,
) -> Result<ChangeSet, String> {
    let answer = match tokio::time::timeout(config.timeout, answer).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(_)) => Err(format!("The {formatter} formatter gave no answer")),
        Err(_) => Err(format!("The {formatter} formatter took longer than {:?}", config.timeout)),
    };
    // Diffing a large text takes a while, so it is kept off the async workers too.
    let diffed = tokio::task::spawn_blocking(move || {
        answer.map(|answer| changes(&text, answer, line_ending, &config))
    });
    diffed.await.unwrap_or_else(|_| Err("Formatting failed".into()))
}

/// The changes from `text` to `answer`, in `line_ending` and with `config`'s cleanups.
fn changes(text: &Rope, answer: Rope, line_ending: LineEnding, config: &FormatConfig) -> ChangeSet {
    let answer = answer.to_string();
    let mut target = Rope::from_str(&normalize_line_endings(&answer, line_ending));
    if let Some(changes) = cleanup::changes(&target, config, line_ending) {
        Transaction::from(changes).apply(&mut target);
    }
    diff::changes(text, &target)
}

/// A save waiting on its formatter. Each ticket gets one answer; one for a replaced ticket is
/// ignored.
pub(crate) struct PendingFormat {
    ticket: u64,
    epoch: u64,
    save: QueuedSave,
}

/// The formatter `buffer`'s language names.
pub(crate) fn formatter_of(buffer: &Buffer) -> Option<String> {
    buffer.language.as_ref()?.config.editor.format.formatter.clone()
}

/// Has `formatter` format `buffer` before `save` is written, in place of a save waiting already.
pub(crate) fn start_save(
    buffer: &SharedBuffer,
    guard: &mut Buffer,
    formatter: String,
    config: FormatConfig,
    save: QueuedSave,
    editor: &EditorConfig,
    dispatch: &DispatchBus,
) {
    guard.format_tickets += 1;
    let (ticket, epoch) = (guard.format_tickets, guard.history.mutation_epoch());
    guard.pending_format = Some(Box::new(PendingFormat { ticket, epoch, save }));
    start(buffer, guard, formatter, config, Target::Save(ticket), editor, dispatch);
}

/// Asks `formatter` for the text `guard` holds as it stands, for `target`.
fn start(
    buffer: &SharedBuffer,
    guard: &Buffer,
    formatter: String,
    config: FormatConfig,
    target: Target,
    editor: &EditorConfig,
    dispatch: &DispatchBus,
) {
    let (buffer_id, epoch, line_ending) =
        (guard.id, guard.history.mutation_epoch(), guard.line_ending);
    let formatter: Arc<str> = formatter.into();
    let request = FormatRequest {
        formatter: Arc::clone(&formatter),
        buffer_id,
        version: epoch,
        text: guard.rope.clone(),
        path: guard.source.path().map(Path::to_owned),
        indentation: guard.indentation(editor),
        line_ending,
    };
    let (answer, answered) = oneshot::channel();
    let (name, text, back) = (Arc::clone(&formatter), guard.rope.clone(), dispatch.clone());
    let buffer = buffer.clone();
    tokio::spawn(async move {
        let outcome = wait(answered, &name, text, line_ending, config).await;
        back.on_loop("format", move |ctx| receive(&buffer, epoch, target, outcome, ctx));
    });
    dispatch.request::<Formatters>(formatter, request, FormatReply { answer });
}

/// Gives `then` to a save waiting on a format of the same text for the same file and returns
/// `None`. Otherwise drops any waiting save and returns its `then`s followed by `then`.
pub(crate) fn join_pending(buffer: &mut Buffer, then: Vec<AfterSave>) -> Option<Vec<AfterSave>> {
    let (epoch, generation) = (buffer.history.mutation_epoch(), buffer.source_generation());
    match buffer.pending_format.as_mut() {
        Some(pending)
            if pending.epoch == epoch && pending.save.snapshot.source_generation == generation =>
        {
            pending.save.then.extend(then);
            None
        }
        _ => {
            let mut earlier = take_pending_save(buffer).map(|save| save.then).unwrap_or_default();
            earlier.extend(then);
            Some(earlier)
        }
    }
}

/// Writes the save waiting on `buffer`'s format unformatted, since the buffer has closed.
pub(crate) fn save_closed(buffer: &SharedBuffer, cwd: &Path) {
    let mut guard = buffer.write();
    let Some(save) = take_pending_save(&mut guard) else { return };
    let name = guard.source.display_name(cwd);
    let notice = format!("Saving {name} unformatted. It was closed while formatting");
    save.dispatch.dispatch_event::<UserNotification>(Notification::warning(notice));
    save::enqueue(buffer, &mut guard, save);
}

/// Drops the pending format, returning the save it was for, aimed at the file the buffer now
/// holds if only that has changed since.
pub(crate) fn take_pending_save(buffer: &mut Buffer) -> Option<QueuedSave> {
    let PendingFormat { epoch, mut save, .. } = *buffer.pending_format.take()?;
    if epoch == buffer.history.mutation_epoch()
        && save.snapshot.source_generation != buffer.source_generation()
    {
        save.snapshot = Snapshot::take(buffer);
    }
    Some(save)
}

/// Acts on a formatter's outcome, as changes to the text asked about at `epoch`: applies it, or
/// says why not.
fn receive(
    buffer: &SharedBuffer,
    epoch: u64,
    target: Target,
    outcome: Result<ChangeSet, String>,
    ctx: &mut CtxMut<'_, Global>,
) {
    let mut guard = buffer.write();
    let (buffer_id, name) = (guard.id, guard.source.display_name(ctx.cwd()).into_owned());
    let notice = match (target, outcome) {
        (Target::Window(window), Ok(changes)) => {
            drop(guard);
            let applied = apply_in(window, buffer_id, &changes, epoch, &name, ctx);
            (!applied).then(|| format!("{name} not formatted. Its window no longer shows it"))
        }
        (Target::Window(_), Err(reason)) => Some(format!("{name} not formatted. {reason}")),
        (Target::Save(ticket), outcome) => {
            let Some(pending) = guard.pending_format.take_if(|pending| pending.ticket == ticket)
            else {
                return;
            };
            let PendingFormat { save, .. } = *pending;
            let languages = ctx.runtime().languages();
            match outcome {
                _ if guard.history.mutation_epoch() != epoch => {
                    save::enqueue(buffer, &mut guard, save);
                    Some(format!("Saving {name} unformatted. It changed while formatting"))
                }
                Ok(changes) => {
                    let refused = !changes.is_empty()
                        && !cleanup::commit(&mut guard, &changes, epoch, languages);
                    let snapshot = Snapshot::take(&mut guard);
                    save::enqueue(buffer, &mut guard, QueuedSave { snapshot, ..save });
                    refused.then(|| format!("Saving {name} unformatted. The format did not apply"))
                }
                Err(reason) => {
                    let (then, dispatch) = (save.then, save.dispatch);
                    let format = guard.format_config(&ctx.config().editor);
                    save::save_now(buffer, &mut guard, &format, then, languages, dispatch);
                    Some(format!("Saving {name} unformatted. {reason}"))
                }
            }
        }
    };
    if let Some(notice) = notice {
        ctx.dispatch().dispatch_event::<UserNotification>(Notification::warning(notice));
    }
}

/// Applies `changes` in `window`'s editor, recording its selection for undo; `false` once the
/// window no longer shows the buffer. Empty changes need no edit.
fn apply_in(
    window: WindowId,
    buffer_id: BufferId,
    changes: &ChangeSet,
    epoch: u64,
    name: &str,
    ctx: &mut CtxMut<'_, Global>,
) -> bool {
    if changes.is_empty() {
        return true;
    }
    let runtime = Arc::clone(ctx.runtime());
    let txn = Transaction::from(changes.clone());
    let dispatch = ctx.dispatch().clone();
    let changed = format!("{name} not formatted. It changed while formatting");
    let Some(mut window) = ctx.window_by_id_mut(window) else { return false };
    let Some(editor) = window.main_widget().typed::<Editor>() else { return false };
    if window.active_buffer_id() != Some(buffer_id) {
        return false;
    }
    window.reach(editor.handle(), move |editor: &mut Editor| {
        if !editor.apply_prepared_edit(&PreparedEdit::new(txn, epoch), &runtime) {
            dispatch.dispatch_event::<UserNotification>(Notification::warning(changed));
        }
    });
    true
}

#[cfg(test)]
mod tests;
