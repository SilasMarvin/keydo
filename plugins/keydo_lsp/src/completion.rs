//! Completion: what could go where you are typing.
//!
//! The list is re-asked for on every keystroke, and then narrowed here. Both halves are
//! needed. A server answers `isIncomplete` to say "ask me again once you have typed more", and
//! the ranges an item carries describe the document as it was when the list was made — so a
//! list kept across keystrokes goes stale. But a server is not obliged to narrow it either:
//! rust-analyzer answers `config.` with every member of the type and expects the client to say
//! which of them the letters since then were reaching for.
//!
//! While the popup is open the editor is in its own mode. That is what lets Up, Down, Enter,
//! Tab and Esc mean something here without meaning it the rest of the time: the keymap is
//! chosen per mode, and everything not bound in this one still falls through to the movement
//! engine, so typing goes on typing.

use keydo_core::event::KeydoEvent;
use keydo_core::mode::register_mode;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowId;
use serde_json::Value;

use crate::apply::TextEdit;
use crate::wire::position::Range;

/// The editor's mode while a completion list is open.
///
/// Its own mode, not a flag, because the keymap is chosen per mode: this is what lets Up,
/// Down, Enter, Tab and Esc mean something here and nothing like it the rest of the time.
/// Everything not bound in it falls through to the movement engine, so typing goes on typing.
pub struct EditorCompleting;

register_mode! {
    EditorCompleting {
        const ID: &'static str = "keydo_lsp.editor.completing";
        const TITLE: &'static str = "Completing";
        const DESCRIPTION: &'static str = "Typing, with a completion list open.";
        const TYPES_TEXT: bool = true;
        type Widget = Editor;
    }
}

/// A server answered a completion request.
pub(crate) struct CompletionResolved;

impl KeydoEvent for CompletionResolved {
    type Payload = ResolvedCompletion;
}

pub(crate) struct ResolvedCompletion {
    pub window_id: WindowId,
    /// The buffer the question was asked about, and its version at the time. An item's
    /// `textEdit` names a range in the document the server had; against any other one it
    /// replaces the wrong span.
    pub buffer_id: BufferId,
    pub asked_at: u64,
    /// Empty closes the popup: the server looked and there is nothing to offer here.
    pub items: Vec<Item>,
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
    /// What replaces what, when the server said where. A server that did not say leaves this
    /// `None` and the text is put in at the cursor.
    pub range: Option<Range>,
    pub text: String,
    /// Edits elsewhere in the file that go with it — the `use` line for a name being imported,
    /// which is most of what makes completion worth having.
    pub additional: Vec<TextEdit>,
}

/// The items out of a `textDocument/completion` answer.
///
/// The result is `CompletionItem[] | CompletionList | null`. A list carries `isIncomplete`,
/// which is a server saying the set will change as more is typed — which is why this is asked
/// again on every keystroke and why the flag needs no handling of its own.
pub(crate) fn items_of(result: &Value) -> Vec<Item> {
    let items = match result {
        Value::Array(items) => items,
        Value::Object(list) => match list.get("items").and_then(Value::as_array) {
            Some(items) => items,
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    items.iter().filter_map(item_of).collect()
}

fn item_of(value: &Value) -> Option<Item> {
    let label = value.get("label")?.as_str()?.trim().to_string();
    if label.is_empty() {
        return None;
    }
    // Where a server says to put it, if it said. `textEdit` is the only form that carries a
    // range; `insertEdit`'s newer two-range shape is read for its `replace`, which is the one
    // that means "instead of the word I am in the middle of".
    let edit = value.get("textEdit");
    let range = edit.and_then(|edit| {
        let range = edit.get("range").or_else(|| edit.get("replace"))?;
        serde_json::from_value::<Range>(range.clone()).ok()
    });
    let text = edit
        .and_then(|edit| Some(edit.get("newText")?.as_str()?.to_string()))
        .or_else(|| Some(value.get("insertText")?.as_str()?.to_string()))
        .unwrap_or_else(|| label.clone());

    // A snippet is a template with holes in it. Nothing here jumps between holes, so what is
    // put in is what the template says with its defaults filled in — which is the useful part
    // of it, and better than typing the `${1:...}` out literally.
    let snippet = value.get("insertTextFormat").and_then(Value::as_u64) == Some(2);
    let text = if snippet { filled_in(&text) } else { text };

    let additional = value
        .get("additionalTextEdits")
        .and_then(Value::as_array)
        .map(|edits| {
            edits
                .iter()
                .filter_map(|edit| serde_json::from_value::<TextEdit>(edit.clone()).ok())
                .collect()
        })
        .unwrap_or_default();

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
    })
}

/// The items `typed` could be reaching for, best first.
///
/// A prefix wins over a match further in, and everything else keeps the order the server gave
/// it — that order is its own ranking, and the only thing worth overriding it for is that the
/// user has since said what they are looking for.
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

// ── Actions ─────────────────────────────────────────────────────────────────

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::ExecutionContext;
use keydo_core::mode::Mode;
use keydo_core::mode::ModeId;
use keydo_core::plugin::PluginResult;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::clap;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;

use crate::LspPlugin;
use crate::apply;
use crate::signature::typed;
use crate::wire::capabilities::Feature;
use crate::wire::position;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct BufferArgs {
    /// Which buffer was typed into. A window showing something else declines.
    pub buffer: u64,
}

/// Takes the selected completion.
pub(crate) struct AcceptCompletion;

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

pub(crate) struct NextCompletion;

impl KeydoAction for NextCompletion {
    const ID: &'static str = "keydo_lsp.next_completion";
    const TITLE: &'static str = "Next Completion";
    const DESCRIPTION: &'static str = "Move down the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(NextCompletion, crate::LspPlugin::next_completion);

pub(crate) struct PrevCompletion;

impl KeydoAction for PrevCompletion {
    const ID: &'static str = "keydo_lsp.prev_completion";
    const TITLE: &'static str = "Previous Completion";
    const DESCRIPTION: &'static str = "Move up the completion list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(PrevCompletion, crate::LspPlugin::prev_completion);

/// Closes the list without taking anything from it.
pub(crate) struct CancelCompletion;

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

/// The completion list a window has open.
pub(crate) struct OpenList {
    items: Vec<Item>,
    selected: usize,
    /// The editor the mode was set on. Held rather than looked up again: a prompt opening
    /// over the list moves the focus, and the mode has to come off the widget it went on.
    editor: keydo_core::window::FocusHandle<Editor>,
    /// What the editor was doing before the list opened, to be put back when it closes.
    /// Remembered rather than named, so this plugin need not know what another calls insert.
    previous_mode: ModeId,
}

impl LspPlugin {
    /// Decides whether this edit is one worth completing after.
    ///
    /// A character that could be part of a name, or one the server named as opening a list —
    /// or a list already open, which keeps asking so the offers follow what is being typed.
    /// Like signature help, the decision is made where the edit lands and the asking is done
    /// by a window, because only a window has a cursor.
    pub(crate) fn maybe_ask_for_completion(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else { return };
        let typed = typed(&edit.changes);
        let worth_asking = tracked.servers.iter().any(|attached| {
            self.capabilities.get(attached).is_some_and(|caps| {
                caps.completion
                    && typed.is_some_and(|text| {
                        let one_name_character = matches!(
                            text.chars().next(),
                            Some(ch) if text.chars().count() == 1
                                && (ch.is_alphanumeric() || ch == '_')
                        );
                        one_name_character
                            || caps.completion_triggers.iter().any(|t| text.ends_with(t.as_str()))
                    })
            })
        });
        if !worth_asking && self.open_completion.is_empty() {
            return;
        }
        // Asked of every window showing this buffer: an edit names no window, and the buffer
        // may be on screen in more than one.
        for window_id in self.windows().collect::<Vec<_>>() {
            let shows_it = ctx
                .window(window_id)
                .and_then(|window| window.active_buffer_id())
                .is_some_and(|active| active == edit.buffer_id);
            if shows_it {
                self.ask_completion(window_id, edit.buffer_id, ctx);
            }
        }
    }

    /// Asks this window's servers what could go where its cursor is.
    pub(crate) fn ask_completion(
        &mut self,
        window_id: WindowId,
        buffer_id: BufferId,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(at) = self.selected(window_id, buffer_id, ctx) else { return };
        let Some(tracked) = self.tracked.get(&buffer_id) else { return };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else { return };
        let asked_at = buffer_arc.read().history.mutation_epoch();
        let params = json!({
            "textDocument": { "uri": tracked.uri },
            "position": at.position,
        });
        let dispatch = ctx.dispatch().clone();
        // Asked as the user types, so "nobody here offers that" and "the server has gone" are
        // ordinary rather than worth a toast on each keystroke.
        let _ = self.ask(
            ctx,
            buffer_id,
            Feature::Completion,
            "textDocument/completion",
            params,
            |_| {
                let dispatch = dispatch.clone();
                Box::new(move |result| {
                    let items = items_of(&result);
                    tracing::debug!("{} completions offered", items.len());
                    dispatch.dispatch_event::<CompletionResolved>(ResolvedCompletion {
                        window_id,
                        buffer_id,
                        asked_at,
                        items,
                    });
                })
            },
        );
    }

    /// Puts an answer in its window's popup, and puts the editor in or out of the mode that
    /// gives the list its keys.
    pub(crate) fn on_completion_resolved(
        &mut self,
        resolved: &ResolvedCompletion,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let window_id = resolved.window_id;
        let asked = (resolved.buffer_id, resolved.asked_at);
        let items = resolved.items.clone();
        // Offers measured against text this window has moved past. A deletion is the one edit
        // that asks nothing new — there is no character typed for a trigger to match — so this
        // is what stands between a backspace and an item replacing a range that has shrunk.
        let showing =
            ctx.window(window_id).and_then(|window| window.active_buffer_id()).and_then(|id| {
                let epoch = ctx.buffers().get(id)?.read().history.mutation_epoch();
                Some((id, epoch))
            });
        if showing != Some(asked) {
            self.close_completion(window_id, ctx);
            return Ok(());
        }
        // Narrowed to what the letters since the trigger were reaching for. The server is not
        // obliged to have done it — rust-analyzer answers `config.` with every member of the
        // type — so the list is matched against the name being typed before it is shown.
        let items = matching(items, &self.typed_prefix(window_id, ctx));
        if items.is_empty() {
            self.close_completion(window_id, ctx);
            return Ok(());
        }
        // A fresh answer is a fresh ranking — the server re-scored for what was just typed —
        // so the selection starts at the top rather than holding a row number that now points
        // at something else.
        // The document's own editor, not whatever holds the focus: the mode belongs on the
        // widget the typing goes to, and it has to come off the same one when the list closes.
        let Some(active) =
            ctx.window(window_id).and_then(|window| window.main_widget().typed::<Editor>())
        else {
            return Ok(());
        };
        let previous_mode = match self.open_completion.get(&window_id) {
            Some(open) => open.previous_mode,
            None => active.mode,
        };
        if let Some(handle) = self.completion_panels.get(&window_id).copied()
            && let Some(mut window) = ctx.window(window_id)
        {
            let showing = items.clone();
            window.with_render(handle, move |panel| panel.show(showing, 0));
        }
        self.open_completion.insert(
            window_id,
            OpenList { items, selected: 0, editor: active.handle, previous_mode },
        );
        if let Some(mut window) = ctx.window(window_id)
            && let Err(err) = window.set_mode(active.handle, EditorCompleting::ID.into())
        {
            tracing::error!("could not enter the completing mode: {err}");
        }
        Ok(())
    }

    /// The name being typed at this window's cursor, as far back as it goes.
    fn typed_prefix(&self, window_id: WindowId, ctx: &mut dyn ExecutionContext) -> String {
        let Some(buffer_id) = ctx.window(window_id).and_then(|window| window.active_buffer_id())
        else {
            return String::new();
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return String::new();
        };
        let Some(window) = ctx.window(window_id) else { return String::new() };
        let Some(editor) = window.main_ref::<Editor>() else {
            return String::new();
        };
        let selection = editor.document.selection().clone();
        let buffer = buffer_arc.read();
        let text = buffer.rope.slice(..);
        let cursor = selection.primary().cursor(text);
        // Only the line, and only back to its start: a name does not span one.
        let line = text.char_to_line(cursor);
        let start = text.line_to_char(line);
        typed_prefix(&text.slice(start..cursor).to_string())
    }

    /// Closes this window's list and gives the editor back the keys it had.
    fn close_completion(&mut self, window_id: WindowId, ctx: &mut dyn ExecutionContext) {
        if let Some(handle) = self.completion_panels.get(&window_id).copied()
            && let Some(mut window) = ctx.window(window_id)
        {
            window.with_render(handle, |panel| panel.close());
        }
        // Only if this window had one open. A window that never opened a list is not in the
        // completing mode, and putting it "back" would be moving it somewhere it never was.
        let Some(open) = self.open_completion.remove(&window_id) else { return };
        // On the editor the mode went on, whatever holds the focus now — and before anything
        // else can fail, because this record is the only thing that knows where to put it
        // back. An editor left in the completing mode answers no keys but the list's, and the
        // list is gone.
        if let Some(mut window) = ctx.window(window_id)
            && let Err(err) = window.set_mode(open.editor, open.previous_mode)
        {
            tracing::error!("could not leave the completing mode: {err}");
        }
    }

    pub(crate) fn accept_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        let Some(window_id) = ctx.window_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(open) = self.open_completion.get(&window_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(item) = open.items.get(open.selected).cloned() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(buffer_id) = ctx.window(window_id).and_then(|window| window.active_buffer_id())
        else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        // Before the list closes: what was typed is what the item replaces, and it is read
        // off the buffer the list was narrowed against.
        let typed = self.typed_prefix(window_id, ctx);
        self.close_completion(window_id, ctx);
        self.insert_completion(window_id, buffer_id, &item, &typed, ctx)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Puts a chosen completion into the buffer.
    ///
    /// The item's own edits, and the ones that come with it — the `use` line for a name being
    /// imported, which is most of what makes completion worth having. All in one transaction,
    /// stated against the document as it is so that none of them moves another.
    fn insert_completion(
        &mut self,
        window_id: WindowId,
        buffer_id: BufferId,
        item: &Item,
        typed: &str,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        if !self.tracked.contains_key(&buffer_id) {
            return Ok(());
        }
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else { return Ok(()) };
        // Measured against the buffer as it is now: the cursor was just read off it, and an
        // edit that arrives after another has landed is dropped rather than misapplied.
        let base_epoch = buffer_arc.read().history.mutation_epoch();
        // A server that said where the completion goes is replacing the half-typed word. One
        // that did not means the same thing — the protocol's default is the word range at the
        // position — and inserting at the cursor instead would leave the letters already
        // typed in front of it: `pri` then `println` reads `priprintln`.
        let range = match item.range {
            Some(range) => range,
            None => match self.selected(window_id, buffer_id, ctx) {
                Some(at) => {
                    let typed_width: usize = typed.chars().map(char::len_utf16).sum();
                    let start = position::Position {
                        line: at.position.line,
                        character: at.position.character.saturating_sub(typed_width),
                    };
                    position::Range { start, end: at.position }
                }
                None => return Ok(()),
            },
        };
        let mut edits: Vec<apply::TextEdit> = item.additional.clone();
        edits.push(apply::TextEdit { range, new_text: item.text.clone() });
        // The same path a rename's edits take into an open buffer: one transaction, through
        // the editor, so it is undoable and the cursor ends up after what was inserted.
        //
        // Every failure from here is reported rather than logged: a key was pressed, and a
        // completion that does not arrive with nothing said is the editor looking broken.
        let request = ActionRequest::typed_widget::<apply::ApplyEdits, _>(apply::ApplyEditsArgs {
            buffer_id,
            base_epoch,
            edits: serde_json::to_string(&edits)?,
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(window_id, invocation);
        }
        Ok(())
    }

    pub(crate) fn next_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        self.move_completion(ctx, 1)
    }

    pub(crate) fn prev_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        self.move_completion(ctx, -1)
    }

    /// Moves the selection, wrapping — a list you can fall off the end of makes you look at it.
    fn move_completion(
        &mut self,
        ctx: &mut dyn ExecutionContext,
        by: isize,
    ) -> keydo_core::action::PluginActionResult {
        let Some(window_id) = ctx.window_id() else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let Some(open) = self.open_completion.get_mut(&window_id) else {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        };
        let len = open.items.len() as isize;
        if len == 0 {
            return Ok(keydo_core::action::PluginActionOutcome::Done);
        }
        open.selected = (open.selected as isize + by).rem_euclid(len) as usize;
        let selected = open.selected;
        if let Some(handle) = self.completion_panels.get(&window_id).copied()
            && let Some(mut window) = ctx.window(window_id)
        {
            window.with_render(handle, move |panel| panel.select(selected));
        }
        Ok(PluginActionOutcome::Done)
    }

    pub(crate) fn cancel_completion(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> keydo_core::action::PluginActionResult {
        if let Some(window_id) = ctx.window_id() {
            self.close_completion(window_id, ctx);
        }
        Ok(keydo_core::action::PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_item_says_what_it_is_and_what_to_type() {
        let result = json!([{
            "label": "push",
            "kind": 2,
            "detail": "fn(&mut self, value: T)",
            "insertText": "push",
        }]);

        let items = items_of(&result);

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "push");
        assert_eq!(items[0].text, "push");
        assert_eq!(items[0].detail.as_deref(), Some("fn(&mut self, value: T)"));
    }

    /// A list and a bare array are the same thing to a reader. `isIncomplete` needs no
    /// handling because the list is asked for again on every keystroke regardless.
    #[test]
    fn a_completion_list_is_read_like_an_array() {
        let result = json!({ "isIncomplete": true, "items": [{ "label": "one" }] });

        assert_eq!(items_of(&result)[0].label, "one");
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

        let range = items_of(&result)[0].range.expect("a range");

        assert_eq!((range.start.character, range.end.character), (4, 7));
    }

    /// The import that comes with the name is most of what makes completion worth having.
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

        let item = &items_of(&result)[0];

        assert_eq!(item.additional.len(), 1);
        assert!(item.additional[0].new_text.contains("HashMap"));
    }

    /// Nothing here jumps between a snippet's holes, so what goes in is the template with its
    /// defaults kept — which beats typing `${1:...}` out literally.
    #[test]
    fn a_snippet_goes_in_with_its_defaults_filled_in() {
        let result = json!([{
            "label": "map",
            "insertText": "map(|${1:x}| $0)",
            "insertTextFormat": 2,
        }]);

        assert_eq!(items_of(&result)[0].text, "map(|x| )");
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

        assert_eq!(items_of(&result)[0].text, "$total");
    }

    #[test]
    fn an_item_with_nothing_to_show_is_not_offered() {
        let result = json!([{ "label": "  " }, { "kind": 1 }, { "label": "real" }]);

        let labels: Vec<String> = items_of(&result).into_iter().map(|i| i.label).collect();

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
            })
            .collect()
    }

    /// The bug this exists for: rust-analyzer answers `config.` with every member of the type
    /// and leaves it to the client to say which of them the letters since then were reaching
    /// for. Without this, typing `de` leaves the first member selected.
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

        let narrowed = matching(items_of(&result), "int");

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
        assert!(items_of(&Value::Null).is_empty());
        assert!(items_of(&json!([])).is_empty());
        assert!(items_of(&json!({ "isIncomplete": false, "items": [] })).is_empty());
    }

    /// A server that only says where to put it, without text, means the label.
    #[test]
    fn an_item_with_no_insert_text_types_its_label() {
        let result = json!([{ "label": "value" }]);

        assert_eq!(items_of(&result)[0].text, "value");
    }
}

/// The floating list the items are shown in.
pub mod panel {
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
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;

    use super::Item;

    const WIDTH: u16 = 60;
    /// Enough to choose from without covering the code being written.
    const MAX_ROWS: usize = 10;
    /// Clear of the status line.
    const BOTTOM_MARGIN: u16 = 1;

    /// A view and nothing else: what to draw and which row is chosen both arrive from the
    /// plugin, which is where the list has to live anyway — accepting one reads it, and a
    /// widget cannot hand anything back.
    #[derive(Default)]
    pub struct CompletionPanel {
        items: Vec<Item>,
        selected: usize,
    }

    impl CompletionPanel {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        pub(crate) fn show(&mut self, items: Vec<Item>, selected: usize) {
            self.items = items;
            self.selected = selected;
        }

        /// Moves the highlight without handing the list over again: an arrow key changes which
        /// row is picked out, not what is in it.
        pub(crate) fn select(&mut self, selected: usize) {
            self.selected = selected;
        }

        pub(crate) fn close(&mut self) {
            self.items.clear();
            self.selected = 0;
        }

        /// The rows on screen, and where the selection sits among them.
        ///
        /// A selection past the bottom scrolls the window down to it, which is what keeps
        /// arrowing through a long list working when only ten rows fit.
        fn window(&self) -> (&[Item], usize) {
            let rows = MAX_ROWS.min(self.items.len());
            let selected = self.selected.min(self.items.len().saturating_sub(1));
            let first = selected.saturating_sub(rows.saturating_sub(1));
            (&self.items[first..first + rows], selected - first)
        }

        fn height(&self, full: Rect) -> u16 {
            if self.items.is_empty() {
                return 0;
            }
            let rows = MAX_ROWS.min(self.items.len()) as u16;
            rows.saturating_add(2).min(full.height.saturating_sub(BOTTOM_MARGIN))
        }
    }

    impl Renderable for CompletionPanel {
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

    impl Floatable for CompletionPanel {
        /// Bottom left, where this editor puts what it has to say about the cursor. Beside it
        /// rather than at it because a floating widget is given the whole frame and nothing
        /// else, so there is no cursor position to anchor to.
        fn floating_area(&self, full: Rect) -> Rect {
            let height = self.height(full);
            if height == 0 {
                return Rect { x: full.x, y: full.y, width: 0, height: 0 };
            }
            Rect {
                x: full.x,
                y: full.y + full.height.saturating_sub(height + BOTTOM_MARGIN),
                width: full.width.min(WIDTH),
                height,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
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
                })
                .collect()
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(CompletionPanel::new().floating_area(full()).height, 0);
            assert_eq!(CompletionPanel::new().window().0.len(), 0);
        }

        #[test]
        fn a_long_list_is_capped_at_what_fits() {
            let mut panel = CompletionPanel::new();
            panel.show(items(200), 0);

            assert_eq!(panel.floating_area(full()).height, MAX_ROWS as u16 + 2);
        }

        /// Arrowing past the tenth row has to keep working, which means the visible window
        /// follows the selection down.
        #[test]
        fn the_visible_rows_follow_the_selection_down_a_long_list() {
            let mut panel = CompletionPanel::new();
            panel.show(items(50), 12);

            let (rows, cursor) = panel.window();

            assert_eq!(rows.len(), MAX_ROWS);
            assert_eq!(rows[cursor].label, "item12", "the selected row is on screen");
        }

        /// A shorter answer with the old row number still in hand draws a row that exists.
        #[test]
        fn a_selection_past_the_end_still_draws() {
            let mut panel = CompletionPanel::new();
            panel.show(items(2), 40);

            let (rows, cursor) = panel.window();

            assert_eq!(rows[cursor].label, "item1");
        }

        #[test]
        fn closing_empties_it() {
            let mut panel = CompletionPanel::new();
            panel.show(items(3), 0);
            panel.close();

            assert_eq!(panel.window().0.len(), 0);
            assert_eq!(panel.floating_area(full()).height, 0);
        }
    }
}
