//! Completion: what could go where you are typing.
//!
//! Asked again on every keystroke, since ranges go stale and servers need not narrow, then
//! narrowed here.
//!
//! The popup is an overlay on the editor: the movement scheme binds its keys in the list's own
//! mode, where they lie over the editor's keys while it is up; every other key reaches the editor.
//! Core removes it when the editor leaves the mode it was typing in, loses focus or is replaced.

use std::collections::HashSet;
use std::sync::Arc;

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::mode::ModeId;
use keydo_core::mode::register_mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::ActiveHandle;
use keydo_core::window::FocusHandle;
use keydo_core::window::WindowId;
use ropey::RopeSlice;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::apply;
use crate::servers::status::ServerKey;
use crate::signature::typed;
use crate::wire::capabilities::Feature;
use crate::wire::position::Position;
use crate::wire::position::Range;
use crate::wire::position::TextEdit;
use crate::wire::position::char_to_position;
use crate::wire::workspace::text_edits;

/// The list's own mode, whose few bindings lie over the editor's while the list is up.
pub struct CompletionList;

register_mode! {
    CompletionList {
        const ID: &'static str = "keydo_lsp.completion_list";
        const TITLE: &'static str = "Completing";
        const DESCRIPTION: &'static str = "Choosing from a completion list.";
        type Widget = panel::CompletionPanel;
    }
}

/// A server answered a completion request.
pub(crate) struct CompletionResolved;

impl KeydoEvent for CompletionResolved {
    type Payload = ResolvedCompletion;
}

pub(crate) struct ResolvedCompletion {
    pub window_id: WindowId,
    /// The request this answers; anything but the window's outstanding one is ignored.
    pub asked_id: i64,
    /// The editor, in the mode the triggering text was typed in, that a new list opens over;
    /// `None` when the question only refreshes a list already up.
    pub anchor: Option<ActiveHandle<Editor>>,
    pub asked: Asked,
    /// Where the cursor was; an answer for anywhere else is not about what is being typed.
    pub cursor: usize,
    /// Empty closes the popup: the server looked and there is nothing to offer here.
    pub items: Vec<Item>,
}

/// A server answered with the extra edits an accepted item left out.
pub(crate) struct CompletionImportsResolved;

impl KeydoEvent for CompletionImportsResolved {
    type Payload = ResolvedImports;
}

pub(crate) struct ResolvedImports {
    pub window_id: WindowId,
    /// The buffer and version at the accept, which the edits were measured against.
    pub accepted: Asked,
    /// Where the accepted name starts; only edits that end at or before it are applied.
    pub name_start: Position,
    pub edits: Vec<TextEdit>,
}

/// The extra edits a `completionItem/resolve` answer carries. Refused whole when any cannot be
/// read, rather than applied in part.
pub(crate) fn extra_edits_of(result: &Value) -> Result<Vec<TextEdit>, String> {
    match result.get("additionalTextEdits").and_then(Value::as_array) {
        Some(edits) => text_edits(edits).map_err(|_| "its edits could not be read".to_string()),
        None => Ok(Vec::new()),
    }
}

/// The edits that still land where the server meant once the name has gone in and the user may
/// have typed on: those ending at or before where the name starts, the same rule a stale list
/// accepts by.
pub(crate) fn landing_before(edits: &[TextEdit], name_start: Position) -> Vec<TextEdit> {
    let key = |at: Position| (at.line, at.character);
    edits.iter().filter(|edit| key(edit.range.end) <= key(name_start)).cloned().collect()
}

/// The buffer and version a list was asked about; its items' ranges hold only while both do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asked {
    pub buffer_id: BufferId,
    pub epoch: u64,
}

impl Asked {
    /// What `window_id` is showing now.
    fn now(window_id: WindowId, ctx: &mut dyn ExecutionContext) -> Option<Asked> {
        let buffer_id = ctx.window(window_id)?.active_buffer_id()?;
        let epoch = ctx.buffers().get(buffer_id)?.read().history.mutation_epoch();
        Some(Asked { buffer_id, epoch })
    }
}

/// One thing that could be typed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// What the row says.
    pub label: String,
    /// What the typed letters are matched against, which is not always the label — a server
    /// offering `into(as Into)` wants that matched as `into`.
    pub filter: String,
    /// The type or signature, shown after the label when there is room.
    pub detail: Option<String>,
    /// The span `text` replaces, when the server said; `None` means the name at the cursor.
    pub range: Option<Range>,
    pub text: String,
    /// Edits elsewhere in the file that go with it — the `use` line for a name being imported.
    pub additional: Vec<TextEdit>,
    /// Who to ask for `additional` on accept, when the server left it out to send on request.
    pub resolve: Option<Resolve>,
}

/// An item as the server sent it, to hand back to `completionItem/resolve`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolve {
    pub server: ServerKey,
    /// Shared, so the list's per-keystroke copies do not copy it.
    pub item: Arc<Value>,
}

/// The items out of a `textDocument/completion` answer: `CompletionItem[] | CompletionList | null`.
///
/// `isIncomplete` needs no handling: every keystroke asks again.
///
/// `resolver` is the server that answered, when it said it fills items in on request.
pub(crate) fn items_of(result: &Value, resolver: Option<&ServerKey>) -> Vec<Item> {
    let items = match result {
        Value::Array(items) => items,
        Value::Object(list) => match list.get("items").and_then(Value::as_array) {
            Some(items) => items,
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    items.iter().filter_map(|item| item_of(item, resolver)).collect()
}

fn item_of(value: &Value, resolver: Option<&ServerKey>) -> Option<Item> {
    let label = value.get("label")?.as_str()?.trim().to_string();
    if label.is_empty() {
        return None;
    }
    // `textEdit` is a `TextEdit` (`range`) or an `InsertReplaceEdit`, whose `replace` spans the
    // whole word.
    let edit = value.get("textEdit");
    let range = edit.and_then(|edit| {
        let range = edit.get("range").or_else(|| edit.get("replace"))?;
        serde_json::from_value::<Range>(range.clone()).ok()
    });
    let text = edit
        .and_then(|edit| Some(edit.get("newText")?.as_str()?.to_string()))
        .or_else(|| Some(value.get("insertText")?.as_str()?.to_string()))
        .unwrap_or_else(|| label.clone());

    // Nothing here jumps between holes, so a snippet goes in with its defaults.
    let snippet = value.get("insertTextFormat").and_then(Value::as_u64) == Some(2);
    let text = if snippet { filled_in(&text) } else { text };

    // An item whose extra edits cannot all be read is not offered, rather than applied in part.
    let sent = value.get("additionalTextEdits").and_then(Value::as_array);
    let additional = match sent {
        Some(edits) => text_edits(edits).ok()?,
        None => Vec::new(),
    };
    // Only what was left out is worth asking for.
    let resolve = resolver
        .filter(|_| sent.is_none())
        .map(|server| Resolve { server: server.clone(), item: Arc::new(value.clone()) });

    let filter = value
        .get("filterText")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| label.clone());
    Some(Item {
        detail: value.get("detail").and_then(Value::as_str).map(str::to_string),
        label,
        filter,
        range,
        text,
        additional,
        resolve,
    })
}

/// The items `typed` could be reaching for: prefix matches, then any match further in, each in
/// the server's order.
pub(crate) fn matching(items: Vec<Item>, typed: &str) -> Vec<Item> {
    if typed.is_empty() {
        return items;
    }
    let typed = typed.to_lowercase();
    let mut scored: Vec<(u8, usize, Item)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(order, item)| {
            let filter = item.filter.to_lowercase();
            let rank = if filter.starts_with(&typed) {
                0
            } else if filter.contains(&typed) {
                1
            } else if subsequence(&filter, &typed) {
                2
            } else {
                return None;
            };
            Some((rank, order, item))
        })
        .collect();
    scored.sort_by_key(|(rank, order, _)| (*rank, *order));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Whether every letter of `typed` appears in `text`, in order. What lets `snp` reach
/// `set_name_prefix` without matching it to everything.
fn subsequence(text: &str, typed: &str) -> bool {
    let mut chars = text.chars();
    typed.chars().all(|wanted| chars.any(|ch| ch == wanted))
}

/// The letters just typed, read back from `before` — the text up to the cursor.
///
/// A completion is reaching for a name, so the letters that count are the ones a name could be
/// made of. Anything else ends it.
pub(crate) fn typed_prefix(before: &str) -> String {
    before
        .chars()
        .rev()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// The edits accepting `item` makes; `name` is the name at the cursor now.
///
/// A stale answer (`!fresh`) replaces up to the cursor, from the item's own start when it is on
/// the name's line and not after it, else from the name's; only additional edits ending before
/// that are kept.
pub(crate) fn edits_for(item: &Item, name: Range, fresh: bool) -> Vec<TextEdit> {
    let key = |at: Position| (at.line, at.character);
    let range = match item.range {
        Some(range) if fresh => range,
        Some(range)
            if range.start.line == name.start.line && key(range.start) <= key(name.start) =>
        {
            Range { start: range.start, end: name.end }
        }
        _ => name,
    };
    let untouched = |edit: &&TextEdit| key(edit.range.end) <= key(range.start);
    let mut edits: Vec<TextEdit> =
        item.additional.iter().filter(|edit| fresh || untouched(edit)).cloned().collect();
    edits.push(TextEdit { range, new_text: item.text.clone() });
    edits
}

/// Where the row labelled `previous` sits in `items`, or the top when it is gone.
pub(crate) fn reselect(items: &[Item], previous: Option<&str>) -> usize {
    previous.and_then(|label| items.iter().position(|item| item.label == label)).unwrap_or(0)
}

/// A single character a name could be made of -- the shape that opens a list unprompted.
fn is_one_name_character(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(ch) if chars.next().is_none() && (ch.is_alphanumeric() || ch == '_'))
}

/// Whether the cursor is still inside the name that starts at `anchor`.
///
/// False once it has moved before the name, or past something a name cannot contain.
pub(crate) fn still_completing(ctx: &mut dyn ExecutionContext, anchor: usize) -> bool {
    let Some((buffer_id, cursor)) = cursor_in_window(ctx) else { return false };
    let Some(buffer) = ctx.buffers().get(buffer_id) else { return false };
    let guard = buffer.read();
    cursor_still_in_name(guard.rope.slice(..), anchor, cursor)
}

/// Whether `cursor` is still inside the name that starts at `anchor` in `text`.
pub(crate) fn cursor_still_in_name(text: RopeSlice<'_>, anchor: usize, cursor: usize) -> bool {
    if cursor < anchor || anchor > text.len_chars() || cursor > text.len_chars() {
        return false;
    }
    text.slice(anchor..cursor).chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// The current window's active buffer and primary cursor.
fn cursor_in_window(ctx: &mut dyn ExecutionContext) -> Option<(BufferId, usize)> {
    let (buffer_id, selection) = {
        let window = ctx.current_window()?;
        let buffer_id = window.active_buffer_id()?;
        let editor = window.main_ref::<Editor>()?;
        (buffer_id, editor.document.selection().clone())
    };
    let buffer = ctx.buffers().get(buffer_id)?;
    let guard = buffer.read();
    Some((buffer_id, selection.primary().cursor(guard.rope.slice(..))))
}

/// A snippet with its placeholders replaced by their defaults.
///
/// `$0`, `$1`, `${1}` and `${1:name}` are the forms in the wild; the last keeps `name`. A `\$`
/// is an escaped dollar and stays one.
fn filled_in(snippet: &str) -> String {
    let mut out = String::with_capacity(snippet.len());
    let mut chars = snippet.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'$') {
            out.push('$');
            chars.next();
            continue;
        }
        if ch != '$' {
            out.push(ch);
            continue;
        }
        match chars.peek() {
            // `$1`, `$0`: a hole with no default, so nothing goes in it.
            Some(digit) if digit.is_ascii_digit() => {
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                }
            }
            Some('{') => {
                chars.next();
                let mut inner = String::new();
                let mut depth = 1;
                for ch in chars.by_ref() {
                    match ch {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    if depth > 0 {
                        inner.push(ch);
                    }
                }
                // `1:name` keeps `name`; a bare `1` keeps nothing.
                if let Some((_, default)) = inner.split_once(':') {
                    out.push_str(default);
                }
            }
            // A dollar that is not a placeholder is a dollar.
            _ => out.push('$'),
        }
    }
    out
}

/// Takes the selected completion.
pub struct AcceptCompletion;

impl KeydoAction for AcceptCompletion {
    const ID: &'static str = "keydo_lsp.accept_completion";
    const TITLE: &'static str = "Accept Completion";
    const DESCRIPTION: &'static str = "Insert the selected completion.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(AcceptCompletion, crate::LspPlugin::accept_completion);

pub struct NextCompletion;

impl KeydoAction for NextCompletion {
    const ID: &'static str = "keydo_lsp.next_completion";
    const TITLE: &'static str = "Next Completion";
    const DESCRIPTION: &'static str = "Move down the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_widget_action_in!(NextCompletion, CompletionList, panel::CompletionPanel::select_next);

pub struct PrevCompletion;

impl KeydoAction for PrevCompletion {
    const ID: &'static str = "keydo_lsp.prev_completion";
    const TITLE: &'static str = "Previous Completion";
    const DESCRIPTION: &'static str = "Move up the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<panel::CompletionPanel>;
}

register_widget_action_in!(PrevCompletion, CompletionList, panel::CompletionPanel::select_prev);

/// Closes the list without taking anything from it.
pub struct CancelCompletion;

impl KeydoAction for CancelCompletion {
    const ID: &'static str = "keydo_lsp.cancel_completion";
    const TITLE: &'static str = "Cancel Completion";
    const DESCRIPTION: &'static str = "Close the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(CancelCompletion, crate::LspPlugin::cancel_completion);

impl LspPlugin {
    /// A typed name character or server trigger, from a server that offers completion.
    pub(crate) fn worth_completing(&self, edit: &BufferEdit) -> bool {
        if edit.typed_in.is_none() {
            return false;
        }
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else { return false };
        let Some(text) = typed(&edit.changes) else { return false };
        tracked.servers.iter().any(|attached| {
            self.capabilities.get(attached).is_some_and(|caps| {
                caps.completion
                    && (is_one_name_character(text)
                        || caps.completion_triggers.iter().any(|t| text.ends_with(t.as_str())))
            })
        })
    }

    /// Asks, asks again, or closes the list in the window the edit was made in.
    pub(crate) fn maybe_ask_for_completion(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(window_id) = edit.window else { return };
        let opens = self.worth_completing(edit);
        if !opens && open_list(window_id, ctx).is_none() {
            return;
        }
        let shows_it = ctx
            .window(window_id)
            .and_then(|window| window.active_buffer_id())
            .is_some_and(|active| active == edit.buffer_id);
        if !shows_it {
            return;
        }
        // An edit that took the cursor out of the name closes the list instead of asking.
        let in_a_name =
            self.name_at_cursor(window_id, ctx).is_some_and(|(_, name)| !name.is_empty());
        if opens || in_a_name {
            let anchor = edit.typed_in.filter(|_| opens);
            self.ask_completion(window_id, edit.buffer_id, anchor, ctx);
        } else {
            self.close_completion(window_id, ctx);
        }
    }

    /// Asks this window's servers what could go where its cursor is. `typed_in` is the mode the
    /// triggering text was typed in, when the answer may open a list.
    pub(crate) fn ask_completion(
        &mut self,
        window_id: WindowId,
        buffer_id: BufferId,
        typed_in: Option<ModeId>,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(at) = self.selected(window_id, buffer_id, ctx) else { return };
        // The editor as it was typed into, even if a key since has moved it to another mode.
        let anchor = typed_in.and_then(|mode| {
            let editor = ctx.window(window_id)?.focused_widget().typed::<Editor>()?;
            Some(ActiveHandle { handle: editor.handle, mode })
        });
        let Some(asked) = Asked::now(window_id, ctx) else { return };
        let Some(tracked) = self.tracked.get(&buffer_id) else { return };
        let cursor = at.offset;
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        let resolvers: HashSet<ServerKey> = self
            .capabilities
            .iter()
            .filter(|(_, caps)| caps.completion_resolve)
            .map(|(attached, _)| attached.clone())
            .collect();
        // Asked as the user types, so "nobody here offers that" and "the server has gone" are
        // ordinary rather than worth a toast on each keystroke.
        let _ = self.ask(
            &dispatch,
            window_id,
            buffer_id,
            Feature::Completion,
            params,
            |attached, asked_id| {
                let dispatch = dispatch.clone();
                let resolver = resolvers.contains(attached).then(|| attached.clone());
                Box::new(move |result| {
                    let items = items_of(&result, resolver.as_ref());
                    tracing::debug!("{} completions offered", items.len());
                    dispatch.dispatch_event::<CompletionResolved>(ResolvedCompletion {
                        window_id,
                        asked_id,
                        anchor,
                        asked,
                        cursor,
                        items,
                    });
                })
            },
        );
    }

    /// Puts an answer in its window's list, mounting the list if none is up.
    pub(crate) fn on_completion_resolved(
        &mut self,
        resolved: &ResolvedCompletion,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let window_id = resolved.window_id;
        if !self.take_answer(window_id, Feature::Completion, resolved.asked_id) {
            return Ok(());
        }
        // Ignore an answer about text or a cursor that has since moved.
        let Some((cursor, prefix)) = self.name_at_cursor(window_id, ctx) else {
            return Ok(());
        };
        if Asked::now(window_id, ctx) != Some(resolved.asked) || cursor != resolved.cursor {
            return Ok(());
        }
        // Servers need not narrow, so narrow to the name being typed.
        let items = matching(resolved.items.clone(), &prefix);
        if items.is_empty() {
            self.close_completion(window_id, ctx);
            return Ok(());
        }
        let start = cursor.saturating_sub(prefix.chars().count());
        let asked = resolved.asked;
        let open = open_list(window_id, ctx);
        let Some(mut window) = ctx.window(window_id) else { return Ok(()) };
        match open {
            Some(list) => window.with_focus(list, move |list| list.show(items, start, asked)),
            // Core drops the mount if the editor has left the mode it was typing in.
            None => {
                let Some(anchor) = resolved.anchor else { return Ok(()) };
                let list = panel::CompletionPanel::new(items, start, asked);
                window.add_floating_overlay::<CompletionList, _>(anchor, list, 246);
            }
        }
        Ok(())
    }

    /// Where `window_id`'s cursor is, and the name being typed at it as far back as it goes.
    ///
    /// Takes an id because `CompletionResolved` runs with no current window.
    fn name_at_cursor(
        &self,
        window_id: WindowId,
        ctx: &mut dyn ExecutionContext,
    ) -> Option<(usize, String)> {
        let buffer_id = ctx.window(window_id)?.active_buffer_id()?;
        let buffer_arc = ctx.buffers().get(buffer_id)?;
        let window = ctx.window(window_id)?;
        let editor = window.main_ref::<Editor>()?;
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        let text = buffer.rope.slice(..);
        let cursor = selection.primary().cursor(text);
        // Only the line, and only back to its start: a name does not span one.
        let line = text.char_to_line(cursor);
        let start = text.line_to_char(line);
        Some((cursor, typed_prefix(&text.slice(start..cursor).to_string())))
    }

    /// Takes this window's list down and withdraws its outstanding question.
    fn close_completion(&mut self, window_id: WindowId, ctx: &mut dyn ExecutionContext) {
        self.withdraw(|feature, asked_by| feature == Feature::Completion && *asked_by == window_id);
        if let Some(list) = open_list(window_id, ctx)
            && let Some(mut window) = ctx.window(window_id)
        {
            window.remove_widget(list.id().widget_id());
        }
    }

    pub(crate) fn accept_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let chosen = ctx.window(window_id).and_then(|window| {
            let (_, list) = window.iter_focus::<panel::CompletionPanel>().next()?;
            list.chosen().map(|(item, asked)| (item.clone(), asked))
        });
        let Some((item, asked)) = chosen else {
            return Ok(PluginActionOutcome::Done);
        };
        // Read before the list closes: the typed letters are what the item replaces.
        let typed = self.name_at_cursor(window_id, ctx).map_or_else(String::new, |(_, it)| it);
        self.close_completion(window_id, ctx);
        let accepted = Asked::now(window_id, ctx);
        let name_start = self.insert_completion(window_id, &item, asked, &typed, ctx)?;
        // The name goes in now; what the server left out follows when it answers, so nothing
        // typed meanwhile is lost.
        if let (Some(resolve), Some(accepted), Some(name_start)) =
            (item.resolve, accepted, name_start)
        {
            self.resolve_imports(window_id, resolve, accepted, name_start, ctx);
        }
        Ok(PluginActionOutcome::Done)
    }

    /// Asks the server for the extra edits an accepted item left out.
    fn resolve_imports(
        &mut self,
        window_id: WindowId,
        resolve: Resolve,
        accepted: Asked,
        name_start: Position,
        ctx: &mut dyn ExecutionContext,
    ) {
        let dispatch = ctx.dispatch().clone();
        let server = resolve.server.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            &resolve.server,
            id,
            "completionItem/resolve",
            Value::clone(&resolve.item),
            Box::new(move |answer| {
                let result = match answer {
                    Ok(result) => result,
                    // The name is in; only what the server would have added is missing.
                    Err(failure) => {
                        tracing::warn!(%server, "completion item not resolved: {failure}");
                        return;
                    }
                };
                match extra_edits_of(&result) {
                    Ok(edits) if edits.is_empty() => {}
                    Ok(edits) => {
                        dispatch.dispatch_event::<CompletionImportsResolved>(ResolvedImports {
                            window_id,
                            accepted,
                            name_start,
                            edits,
                        })
                    }
                    Err(reason) => dispatch.dispatch_event::<UserNotification>(
                        Notification::error(format!("Completion's import skipped: {reason}")),
                    ),
                }
            }),
        );
    }

    /// Applies the extra edits the server sent for an accepted item, as their own undo step.
    pub(crate) fn on_completion_imports_resolved(
        &mut self,
        resolved: &ResolvedImports,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let Some(now) = Asked::now(resolved.window_id, ctx) else { return Ok(()) };
        if now.buffer_id != resolved.accepted.buffer_id {
            return Ok(());
        }
        if self.edited_elsewhere(resolved.accepted, resolved.window_id) {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(
                "Completion's import skipped: the file was edited while it was fetched".to_string(),
            ));
            return Ok(());
        }
        let edits = landing_before(&resolved.edits, resolved.name_start);
        if edits.is_empty() {
            return Ok(());
        }
        let request = ActionRequest::typed_widget::<apply::ApplyEdits, _>(apply::ApplyEditsArgs {
            buffer_id: now.buffer_id,
            base_epoch: now.epoch,
            edits: serde_json::to_string(&edits)?,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Applies the item's edit and its additional edits in one transaction. Returns where the
    /// name starts, or `None` when nothing was inserted.
    fn insert_completion(
        &mut self,
        window_id: WindowId,
        item: &Item,
        asked: Asked,
        typed: &str,
        ctx: &mut dyn ExecutionContext,
    ) -> anyhow::Result<Option<Position>> {
        let Some(now) = Asked::now(window_id, ctx) else { return Ok(None) };
        if now.buffer_id != asked.buffer_id || !self.tracked.contains_key(&now.buffer_id) {
            return Ok(None);
        }
        if self.edited_elsewhere(asked, window_id) {
            ctx.dispatch().dispatch_event::<UserNotification>(Notification::error(
                "Completion skipped: the file was edited while the list was open".to_string(),
            ));
            return Ok(None);
        }
        let Some(at) = self.selected(window_id, now.buffer_id, ctx) else { return Ok(None) };
        let Some(buffer_arc) = ctx.buffers().get(now.buffer_id) else { return Ok(None) };
        let name = {
            let buffer = buffer_arc.read();
            let start = at.offset.saturating_sub(typed.chars().count());
            Range { start: char_to_position(buffer.rope.slice(..), start), end: at.position }
        };
        let edits = edits_for(item, name, now == asked);
        let name_start = edits.last().map(|edit| edit.range.start);
        // One transaction through the editor, so it is undone as one.
        let request = ActionRequest::typed_widget::<apply::ApplyEdits, _>(apply::ApplyEditsArgs {
            buffer_id: now.buffer_id,
            base_epoch: now.epoch,
            edits: serde_json::to_string(&edits)?,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(window_id, invocation);
        }
        Ok(name_start)
    }

    /// Records who made `edit`, for [`Self::edited_elsewhere`].
    pub(crate) fn note_author(&mut self, edit: &BufferEdit) {
        self.edited_by.entry(edit.buffer_id).or_default().insert(edit.window, edit.version);
    }

    /// Records a reload from disk, which no window made and which announces no edit.
    pub(crate) fn note_reload(&mut self, buffer_id: BufferId, epoch: u64) {
        self.edited_by.entry(buffer_id).or_default().insert(None, epoch);
    }

    /// Whether anything but `window_id`'s own editing changed the buffer since `asked`. The
    /// item's positions only survive this window's typing, which happens at the cursor.
    fn edited_elsewhere(&self, asked: Asked, window_id: WindowId) -> bool {
        self.edited_by.get(&asked.buffer_id).is_some_and(|authors| {
            authors
                .iter()
                .any(|(author, version)| *author != Some(window_id) && *version > asked.epoch)
        })
    }

    pub(crate) fn cancel_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        if let Some(window_id) = ctx.current_window_id() {
            self.close_completion(window_id, ctx);
        }
        Ok(PluginActionOutcome::Done)
    }
}

/// The list `window_id` has up, if it has one.
fn open_list(
    window_id: WindowId,
    ctx: &mut dyn ExecutionContext,
) -> Option<FocusHandle<panel::CompletionPanel>> {
    let window = ctx.window(window_id)?;
    window.iter_focus::<panel::CompletionPanel>().next().map(|(handle, _)| handle)
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::events::BufferEdit;
    use keydo_core::transaction::Transaction;
    use ropey::Rope;
    use serde_json::json;

    use super::*;
    use crate::wire::capabilities::Capabilities;

    fn completing_server() -> crate::servers::status::ServerKey {
        crate::servers::status::ServerKey {
            name: "rust-analyzer".into(),
            root: std::path::PathBuf::from("/work"),
        }
    }

    /// A plugin that tracks one buffer against one server that offers completion.
    fn plugin_completing(buffer_id: keydo_core::buffer::BufferId) -> LspPlugin {
        let attached = completing_server();
        let mut plugin = LspPlugin::default();
        let path = std::path::PathBuf::from("/work/a.rs");
        plugin.tracked.insert(
            buffer_id,
            crate::TrackedBuffer {
                uri: crate::wire::uri::from_path(&path),
                path,
                language_id: "rust".into(),
                servers: vec![attached.clone()],
            },
        );
        plugin
            .capabilities
            .insert(attached, Capabilities { completion: true, ..Capabilities::default() });
        plugin
    }

    /// One inserted character in window 3, typed in insert or written some other way.
    fn one_character(buffer_id: BufferId, typed: bool) -> BufferEdit {
        let typed_in = typed.then(|| ModeId::new("test.insert"));
        let start = Rope::from_str("let tot\n");
        let txn = Transaction::change(&start, [(7, 7, Some("a".into()))].into_iter());
        BufferEdit {
            buffer_id,
            changes: txn.changes().clone(),
            version: 1,
            window: Some(3),
            typed_in,
        }
    }

    /// `edit` as made by `window` and producing `version`.
    fn authored(window: Option<WindowId>, version: u64) -> BufferEdit {
        BufferEdit { window, version, typed_in: None, ..one_character(1, false) }
    }

    #[test]
    fn only_another_authors_edit_since_the_list_was_asked_for_counts_as_elsewhere() {
        let mut plugin = plugin_completing(1);
        let asked = Asked { buffer_id: 1, epoch: 4 };
        plugin.note_author(&authored(Some(2), 4));
        plugin.note_author(&authored(None, 3));
        plugin.note_author(&authored(Some(3), 6));
        assert!(!plugin.edited_elsewhere(asked, 3), "its own typing, and others' from before");

        plugin.note_author(&authored(None, 7));
        assert!(plugin.edited_elsewhere(asked, 3), "a server edit since");
        assert!(
            !plugin.edited_elsewhere(Asked { buffer_id: 2, epoch: 4 }, 3),
            "another buffer's edits say nothing about this one"
        );

        let mut plugin = plugin_completing(1);
        plugin.note_author(&authored(Some(2), 5));
        assert!(plugin.edited_elsewhere(asked, 3), "another window's edit since");

        let mut plugin = plugin_completing(1);
        plugin.note_author(&authored(Some(3), 6));
        plugin.note_reload(1, 7);
        assert!(plugin.edited_elsewhere(asked, 3), "a reload from disk since");
    }

    #[test]
    fn a_character_the_user_typed_opens_a_list() {
        let buffer_id = 1;
        let plugin = plugin_completing(buffer_id);
        assert!(plugin.worth_completing(&one_character(buffer_id, true)));
    }

    #[test]
    fn a_character_an_action_inserted_does_not() {
        let buffer_id = 1;
        let plugin = plugin_completing(buffer_id);
        assert!(
            !plugin.worth_completing(&one_character(buffer_id, false)),
            "helix `r`, a paste and an undo all have this shape"
        );
    }

    fn at(line: usize, character: usize) -> Position {
        Position { line, character }
    }

    fn range(start: Position, end: Position) -> Range {
        Range { start, end }
    }

    /// `println` offered for `pri` on line 3, with a `use` on line 0 to go with it.
    fn println_item() -> Item {
        Item {
            label: "println".into(),
            filter: "println".into(),
            detail: None,
            range: Some(range(at(3, 4), at(3, 7))),
            text: "println".into(),
            additional: vec![
                TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use io;\n".into() },
                TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() },
            ],
            resolve: None,
        }
    }

    #[test]
    fn a_fresh_item_goes_where_the_server_said_with_everything_it_brings() {
        let edits = edits_for(&println_item(), range(at(3, 4), at(3, 7)), true);

        assert_eq!(edits.len(), 3);
        assert_eq!(edits[2].range, range(at(3, 4), at(3, 7)));
    }

    #[test]
    fn an_item_the_buffer_has_moved_past_replaces_the_name_as_typed_now() {
        // `prin` typed since the answer: the server's 4..7 would leave the `n` behind.
        let edits = edits_for(&println_item(), range(at(3, 4), at(3, 8)), false);

        let texts: Vec<&str> = edits.iter().map(|edit| edit.new_text.as_str()).collect();
        assert_eq!(texts, ["use io;\n", "println"], "an edit after the name may have moved");
        assert_eq!(edits[1].range, range(at(3, 4), at(3, 8)));
    }

    #[test]
    fn a_stale_item_that_starts_before_the_name_still_replaces_from_there() {
        // A postfix `x.match` item covers `x.` as well as the typed `ma`.
        let item = Item { range: Some(range(at(3, 0), at(3, 4))), ..println_item() };

        let edits = edits_for(&item, range(at(3, 2), at(3, 5)), false);

        assert_eq!(edits.last().expect("the item").range, range(at(3, 0), at(3, 5)));
        assert_eq!(edits.len(), 2, "the `use` above survives, the edit after the name does not");
    }

    #[test]
    fn an_item_with_no_range_replaces_the_name() {
        let item = Item { range: None, ..println_item() };

        assert_eq!(edits_for(&item, range(at(3, 4), at(3, 7)), true)[2].range.start, at(3, 4));
    }

    #[test]
    fn a_new_answer_keeps_the_row_that_was_chosen() {
        let items = matching(
            ["print", "println", "prinln"]
                .map(|label| Item { label: label.into(), filter: label.into(), ..println_item() })
                .to_vec(),
            "pri",
        );

        assert_eq!(reselect(&items, Some("println")), 1);
        assert_eq!(reselect(&items, Some("gone")), 0, "the top once it is not offered");
        assert_eq!(reselect(&items, None), 0);
    }

    #[test]
    fn the_list_lives_as_long_as_the_name_under_the_cursor() {
        let rope = Rope::from_str("let total = 1;\n");
        let text = rope.slice(..);
        // `total` runs 4..9.
        assert!(cursor_still_in_name(text, 4, 9), "at the end of the name");
        assert!(cursor_still_in_name(text, 4, 6), "part way through it");
        assert!(cursor_still_in_name(text, 4, 4), "at its start");
        assert!(!cursor_still_in_name(text, 4, 3), "moved before it");
        assert!(!cursor_still_in_name(text, 4, 10), "moved past the space after it");
        assert!(!cursor_still_in_name(text, 4, 999), "past the end of the buffer");
    }

    #[test]
    fn an_item_says_what_it_is_and_what_to_type() {
        let result = json!([{
            "label": "push",
            "kind": 2,
            "detail": "fn(&mut self, value: T)",
            "insertText": "push",
        }]);

        let items = items_of(&result, None);

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "push");
        assert_eq!(items[0].text, "push");
        assert_eq!(items[0].detail.as_deref(), Some("fn(&mut self, value: T)"));
    }

    /// A list and a bare array are the same thing to a reader.
    #[test]
    fn an_item_with_an_unreadable_extra_edit_is_not_offered() {
        let good = json!({
            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
            "newText": "use std::io;\n",
        });
        let result = json!([
            { "label": "stdin", "additionalTextEdits": [good.clone(), { "range": 7 }] },
            { "label": "stdout", "additionalTextEdits": [good] },
        ]);

        let labels: Vec<String> =
            items_of(&result, None).into_iter().map(|item| item.label).collect();

        assert_eq!(labels, ["stdout"]);
    }

    #[test]
    fn a_completion_list_is_read_like_an_array() {
        let result = json!({ "isIncomplete": true, "items": [{ "label": "one" }] });

        assert_eq!(items_of(&result, None)[0].label, "one");
    }

    /// The range is what makes a completion replace the half-typed word rather than land next
    /// to it.
    #[test]
    fn a_text_edit_says_what_it_replaces() {
        let result = json!([{
            "label": "println!",
            "textEdit": {
                "range": {
                    "start": { "line": 3, "character": 4 },
                    "end": { "line": 3, "character": 7 },
                },
                "newText": "println!",
            },
        }]);

        let range = items_of(&result, None)[0].range.expect("a range");

        assert_eq!((range.start.character, range.end.character), (4, 7));
    }

    #[test]
    fn the_edits_that_come_with_it_are_kept() {
        let result = json!([{
            "label": "HashMap",
            "additionalTextEdits": [{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 0 },
                },
                "newText": "use std::collections::HashMap;\n",
            }],
        }]);

        let item = &items_of(&result, None)[0];

        assert_eq!(item.additional.len(), 1);
        assert!(item.additional[0].new_text.contains("HashMap"));
    }

    /// A snippet goes in as its template with the defaults kept.
    #[test]
    fn a_snippet_goes_in_with_its_defaults_filled_in() {
        let result = json!([{
            "label": "map",
            "insertText": "map(|${1:x}| $0)",
            "insertTextFormat": 2,
        }]);

        assert_eq!(items_of(&result, None)[0].text, "map(|x| )");
    }

    #[test]
    fn a_placeholder_with_no_default_leaves_nothing_behind() {
        assert_eq!(filled_in("if $1 {\n    $0\n}"), "if  {\n    \n}");
        assert_eq!(filled_in("${1}call()"), "call()");
    }

    /// An escaped dollar is a dollar, and one that is not a placeholder is too.
    #[test]
    fn a_dollar_that_is_not_a_placeholder_survives() {
        assert_eq!(filled_in("cost: \\$5"), "cost: $5");
        assert_eq!(filled_in("a $ b"), "a $ b");
    }

    /// Only a snippet is read as one. A plain item containing a dollar is text.
    #[test]
    fn plain_text_is_not_read_as_a_snippet() {
        let result = json!([{ "label": "price", "insertText": "$total", "insertTextFormat": 1 }]);

        assert_eq!(items_of(&result, None)[0].text, "$total");
    }

    #[test]
    fn an_item_with_nothing_to_show_is_not_offered() {
        let result = json!([{ "label": "  " }, { "kind": 1 }, { "label": "real" }]);

        let labels: Vec<String> = items_of(&result, None).into_iter().map(|i| i.label).collect();

        assert_eq!(labels, ["real"]);
    }

    fn labelled(labels: &[&str]) -> Vec<Item> {
        labels
            .iter()
            .map(|label| Item {
                label: (*label).into(),
                filter: (*label).into(),
                detail: None,
                range: None,
                text: (*label).into(),
                additional: Vec::new(),
                resolve: None,
            })
            .collect()
    }

    /// rust-analyzer answers `config.` with every member; the typed letters must narrow it.
    #[test]
    fn the_letters_typed_since_narrow_the_list() {
        let items = labelled(&["name", "count", "describe", "into"]);

        let narrowed = matching(items, "de");

        assert_eq!(narrowed.len(), 1);
        assert_eq!(narrowed[0].label, "describe");
    }

    #[test]
    fn a_prefix_beats_a_match_further_in() {
        let items = labelled(&["undo", "download"]);

        let narrowed = matching(items, "do");

        assert_eq!(narrowed[0].label, "download", "starts with it");
        assert_eq!(narrowed[1].label, "undo");
    }

    /// Letters in order, not all together: what lets `snp` reach `set_name_prefix`.
    #[test]
    fn scattered_letters_still_reach_a_name() {
        let narrowed = matching(labelled(&["set_name_prefix", "other"]), "snp");

        assert_eq!(narrowed.len(), 1);
        assert_eq!(narrowed[0].label, "set_name_prefix");
    }

    #[test]
    fn matching_ignores_case() {
        assert_eq!(matching(labelled(&["HashMap"]), "hash").len(), 1);
        assert_eq!(matching(labelled(&["hashmap"]), "HASH").len(), 1);
    }

    /// The server's order is its ranking, kept for everything the typing does not separate.
    #[test]
    fn items_the_typing_does_not_separate_keep_the_servers_order() {
        let narrowed = matching(labelled(&["alpha", "beta", "gamma"]), "a");

        assert_eq!(
            narrowed.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["alpha", "beta", "gamma"],
            "all match; none of them by prefix except the first"
        );
    }

    #[test]
    fn nothing_typed_is_the_whole_list() {
        assert_eq!(matching(labelled(&["a", "b"]), "").len(), 2);
    }

    /// A server that wants something matched differently from how it is shown says so, and
    /// `into(as Into)` is meant to be reached by typing `into`.
    #[test]
    fn a_server_can_say_what_to_match_against() {
        let result = json!([{ "label": "into(as Into)", "filterText": "into" }]);

        let narrowed = matching(items_of(&result, None), "int");

        assert_eq!(narrowed.len(), 1);
        assert_eq!(narrowed[0].label, "into(as Into)");
    }

    #[test]
    fn the_typed_letters_are_the_name_being_written() {
        assert_eq!(typed_prefix("    config.desc"), "desc");
        assert_eq!(typed_prefix("    config."), "");
        assert_eq!(typed_prefix("let x = foo_bar"), "foo_bar");
        assert_eq!(typed_prefix(""), "");
    }

    #[test]
    fn nothing_to_offer_is_not_an_error() {
        assert!(items_of(&Value::Null, None).is_empty());
        assert!(items_of(&json!([]), None).is_empty());
        assert!(items_of(&json!({ "isIncomplete": false, "items": [] }), None).is_empty());
    }

    #[test]
    fn an_item_that_left_its_extra_edits_out_is_resolved_by_the_server_that_sent_it() {
        let server = completing_server();
        let sent = json!({ "label": "HashMap", "data": { "imports": ["std::collections"] } });
        let result = json!([sent.clone(), { "label": "Vec", "additionalTextEdits": [] }]);

        let items = items_of(&result, Some(&server));

        assert_eq!(
            items[0].resolve,
            Some(Resolve { server, item: Arc::new(sent) }),
            "sent back as it came"
        );
        assert_eq!(items[1].resolve, None, "it sent its extra edits, even if none");
    }

    #[test]
    fn nothing_is_resolved_from_a_server_that_did_not_say_it_resolves() {
        let result = json!([{ "label": "HashMap", "data": { "imports": [] } }]);

        assert_eq!(items_of(&result, None)[0].resolve, None);
    }

    #[test]
    fn a_resolve_answer_brings_the_extra_edits_the_server_filled_in() {
        let answer = json!({
            "label": "HashMap",
            "additionalTextEdits": [{
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                "newText": "use std::collections::HashMap;\n",
            }],
        });

        let edits = extra_edits_of(&answer).expect("readable");

        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].new_text, "use std::collections::HashMap;\n");
        assert_eq!(extra_edits_of(&json!({ "label": "Vec" })), Ok(Vec::new()), "none to add");
    }

    #[test]
    fn a_resolve_answer_with_an_unreadable_extra_edit_is_refused() {
        let answer = json!({ "label": "HashMap", "additionalTextEdits": [{ "newText": "x" }] });

        assert!(extra_edits_of(&answer).is_err());
    }

    #[test]
    fn only_extra_edits_ending_before_the_name_land_after_it_went_in() {
        let above = TextEdit { range: range(at(0, 0), at(0, 0)), new_text: "use a;\n".into() };
        let touching = TextEdit { range: range(at(3, 0), at(3, 4)), new_text: "b".into() };
        let after = TextEdit { range: range(at(3, 9), at(3, 9)), new_text: "!".into() };

        let kept = landing_before(&[above.clone(), touching.clone(), after], at(3, 4));

        assert_eq!(kept, [above, touching], "up to and including the name's start");
    }

    /// A server that only says where to put it, without text, means the label.
    #[test]
    fn an_item_with_no_insert_text_types_its_label() {
        let result = json!([{ "label": "value" }]);

        assert_eq!(items_of(&result, None)[0].text, "value");
    }
}

/// The floating list the items are shown in.
pub mod panel {
    use keydo_core::action::WidgetActionOutcome;
    use keydo_core::action::WidgetActionResult;
    use keydo_core::context::ExecutionContext;
    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::style::Style;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::text::Span;
    use keydo_core::plugin::deps::ratatui::widgets::Block;
    use keydo_core::plugin::deps::ratatui::widgets::BorderType;
    use keydo_core::plugin::deps::ratatui::widgets::Borders;
    use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
    use keydo_core::plugin::deps::ratatui::widgets::Widget;
    use keydo_core::tui::widget::CurrentWidget;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Focusable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;
    use keydo_core::tui::widget::WidgetId;

    use super::Asked;
    use super::Item;
    use super::reselect;
    use super::still_completing;
    use crate::ui::panel;

    const WIDTH: u16 = 60;
    /// Enough to choose from without covering the code being written.
    const MAX_ROWS: usize = 10;

    /// The offers for the name being typed, and which one is chosen.
    pub struct CompletionPanel {
        items: Vec<Item>,
        selected: usize,
        /// Where the name being completed starts; the list closes once the cursor leaves it.
        start: usize,
        asked: Asked,
    }

    impl CompletionPanel {
        pub(crate) fn new(items: Vec<Item>, start: usize, asked: Asked) -> Self {
            Self { items, selected: 0, start, asked }
        }

        /// Replaces the offers, keeping the chosen row if it is still among them.
        pub(crate) fn show(&mut self, items: Vec<Item>, start: usize, asked: Asked) {
            let previous = self.items.get(self.selected).map(|item| item.label.clone());
            self.selected = reselect(&items, previous.as_deref());
            self.items = items;
            self.start = start;
            self.asked = asked;
        }

        /// The chosen item, and what it was measured against.
        pub(crate) fn chosen(&self) -> Option<(&Item, Asked)> {
            Some((self.items.get(self.selected)?, self.asked))
        }

        pub(crate) fn select_next(
            &mut self,
            _: WidgetId,
            _: &(),
            _: &mut dyn ExecutionContext,
        ) -> WidgetActionResult<Self> {
            self.step(1);
            Ok(WidgetActionOutcome::Done)
        }

        pub(crate) fn select_prev(
            &mut self,
            _: WidgetId,
            _: &(),
            _: &mut dyn ExecutionContext,
        ) -> WidgetActionResult<Self> {
            self.step(-1);
            Ok(WidgetActionOutcome::Done)
        }

        /// Moves the selection, wrapping at either end.
        fn step(&mut self, by: isize) {
            let len = self.items.len() as isize;
            if len > 0 {
                self.selected = (self.selected as isize + by).rem_euclid(len) as usize;
            }
        }

        /// The rows on screen, scrolled so the selection stays visible, and its index among them.
        fn window(&self) -> (&[Item], usize) {
            let rows = MAX_ROWS.min(self.items.len());
            let selected = self.selected.min(self.items.len().saturating_sub(1));
            let first = selected.saturating_sub(rows.saturating_sub(1));
            (&self.items[first..first + rows], selected - first)
        }

        fn height(&self, full: Rect) -> u16 {
            panel::bordered_height(full, MAX_ROWS.min(self.items.len()) as u16)
        }
    }

    impl Renderable for CompletionPanel {
        /// Removes itself once the cursor leaves the name being completed.
        fn settle(&mut self, ctx: &mut dyn ExecutionContext, current: CurrentWidgetContext) {
            if still_completing(ctx, self.start) {
                return;
            }
            if let CurrentWidget::Focus(this) = current.widget
                && let Some(mut window) = ctx.current_window()
            {
                window.remove_widget(this.id.widget_id());
            }
        }

        fn render(
            &mut self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            if self.items.is_empty() {
                return;
            }
            let theme = ctx.runtime().theme();
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme.get("ui.notification.info"));
            let inner = block.inner(area);
            block.render(area, buf);

            let plain = theme.get("ui.notification.text");
            let chosen = theme.try_get("ui.selection").unwrap_or_else(|| Style::new().reversed());
            let dim = theme.try_get("ui.virtual").unwrap_or(plain);
            let (rows, cursor) = self.window();
            let lines: Vec<Line> = rows
                .iter()
                .enumerate()
                .map(|(row, item)| {
                    let style = if row == cursor { chosen } else { plain };
                    let mut spans = vec![Span::styled(item.label.clone(), style)];
                    if let Some(detail) = &item.detail {
                        spans.push(Span::styled(format!("  {detail}"), dim));
                    }
                    Line::from(spans)
                })
                .collect();
            Paragraph::new(lines).render(inner, buf);
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// An overlay: its keys arrive as actions bound in its mode, never as raw input.
    impl Focusable for CompletionPanel {}

    impl Floatable for CompletionPanel {
        /// Bottom left: a floating widget gets the frame, not the cursor position.
        fn floating_area(&self, full: Rect) -> Rect {
            panel::bottom_left(full, WIDTH, self.height(full))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        fn panel_of(count: usize) -> CompletionPanel {
            CompletionPanel::new(items(count), 0, Asked { buffer_id: 1, epoch: 0 })
        }

        fn items(count: usize) -> Vec<Item> {
            (0..count)
                .map(|n| Item {
                    label: format!("item{n}"),
                    filter: format!("item{n}"),
                    detail: None,
                    range: None,
                    text: format!("item{n}"),
                    additional: Vec::new(),
                    resolve: None,
                })
                .collect()
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(panel_of(0).floating_area(full()).height, 0);
            assert_eq!(panel_of(0).window().0.len(), 0);
        }

        #[test]
        fn a_long_list_is_capped_at_what_fits() {
            let panel = panel_of(200);

            assert_eq!(panel.floating_area(full()).height, MAX_ROWS as u16 + 2);
        }

        #[test]
        fn the_visible_rows_follow_the_selection_down_a_long_list() {
            let mut panel = panel_of(50);
            panel.step(12);

            let (rows, cursor) = panel.window();

            assert_eq!(rows.len(), MAX_ROWS);
            assert_eq!(rows[cursor].label, "item12", "the selected row is on screen");
        }

        #[test]
        fn stepping_wraps_at_either_end() {
            let mut panel = panel_of(3);

            panel.step(-1);
            assert_eq!(panel.selected, 2, "up from the top is the bottom");
            panel.step(1);
            assert_eq!(panel.selected, 0, "and down from the bottom is the top");
        }

        #[test]
        fn a_new_answer_keeps_the_chosen_row_where_it_went() {
            let mut panel = panel_of(3);
            panel.step(1);

            let mut reordered = items(3);
            reordered.rotate_left(1);
            panel.show(reordered, 0, Asked { buffer_id: 1, epoch: 1 });

            assert_eq!(panel.chosen().expect("a row").0.label, "item1");
        }
    }
}
