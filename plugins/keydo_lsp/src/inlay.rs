//! Inlay hints: the types and parameter names a server can see but the file does not say.
//!
//! These are text that is not in the document, drawn inside the line, which is a different
//! thing from a highlight: the real characters move over to make room and every coordinate
//! downstream — soft wrap, the cursor, a click — has to agree about the width. That is why
//! they go through the formatter's inline annotations rather than the renderer.
//!
//! They live in marks for the same reason diagnostics do. A hint sits between two characters
//! and the file keeps changing under it, so the position has to follow the text rather than be
//! recomputed; a mark does that for free, and one asked-for-then-edited hint stays where it
//! belongs until the next answer replaces it.

use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::Feature;
use crate::wire::position;
use crate::wire::position::Position;

/// Below diagnostics: a squiggle is about a mistake and a hint is about a fact.
const HINT_PRIORITY: i32 = 100;

/// A server answered an inlay hint request.
pub struct HintsResolved;

impl KeydoEvent for HintsResolved {
    type Payload = ResolvedHints;
}

pub struct ResolvedHints {
    pub buffer_id: BufferId,
    pub server: ServerKey,
    /// Which request this answers. A cancelled one answers too, and by then the request that
    /// replaced it already holds the slot — which this must not clear, or nothing will cancel
    /// it and the older of two answers can land last and win.
    pub id: i64,
    /// The buffer's version when the question went out. A hint names a position, not a span, so
    /// there is nothing in a late answer to notice that the text moved under it: anchored
    /// against a rope it was not measured on, every hint lands somewhere plausible and wrong.
    pub asked_at: u64,
    /// `None` when the server did not answer. An empty list is the server saying there is
    /// nothing to show, which clears what it said last time; no answer at all leaves those
    /// hints alone, because they are anchored in marks and have moved with the text.
    ///
    /// Still in LSP coordinates: they resolve against the buffer as it is when they land,
    /// which may already be later than when they were asked for.
    pub hints: Option<Vec<Hint>>,
}

/// One hint, as it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub position: Position,
    /// Already including whatever padding the server asked for, because a hint is drawn as one
    /// run of text and the padding is part of how it reads.
    pub text: String,
}

/// A hint anchored in the buffer. The mark carries the position; this carries the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchored {
    pub text: String,
    /// The server that said it, so one server's answer replaces only its own hints. The whole
    /// key, because two projects open at once run two servers under one name.
    pub server: ServerKey,
}

pub struct Hints;

impl MarkNamespace for Hints {
    const NAME: &'static str = "lsp.inlay_hints";
    type Payload = Anchored;

    fn defaults() -> MarkOptions {
        MarkOptions {
            // A hint describes the gap between two characters rather than any text of its own,
            // so there is nothing for it to outlive. It moves with the text and stays.
            invalidate: false,
            ..MarkOptions::default()
        }
    }
}

/// The hints out of a `textDocument/inlayHint` answer.
///
/// A label is either a string or a list of parts — the parts exist so a server can attach a
/// location to each piece, for a type name you can jump to. Nothing here jumps, so the parts
/// are read for their text and joined, which is what they read as anyway.
pub fn from_wire(result: &Value) -> Vec<Hint> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(hint_of).collect()
}

fn hint_of(item: &Value) -> Option<Hint> {
    let position = serde_json::from_value::<Position>(item.get("position")?.clone()).ok()?;
    let label = item.get("label")?;
    let text = match label {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| Some(part.get("value")?.as_str()?.to_string()))
            .collect::<Vec<_>>()
            .join(""),
        _ => return None,
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return None;
    }
    // The server says whether it wants a space either side. It is asking for a hint that reads
    // as part of the line rather than one jammed against a bracket.
    let pad = |flag: &str| item.get(flag).and_then(Value::as_bool).unwrap_or(false);
    let left = if pad("paddingLeft") { " " } else { "" };
    let right = if pad("paddingRight") { " " } else { "" };
    Some(Hint { position, text: format!("{left}{text}{right}") })
}

impl LspPlugin {
    /// Asks every server that offers them for this buffer's hints, once the editing stops.
    pub(crate) fn pull_due_hints(&mut self, ctx: &mut dyn ExecutionContext) {
        for buffer_id in std::mem::take(&mut self.stale_hints) {
            self.pull_hints(buffer_id, ctx);
        }
    }

    /// Asks for the whole file at once rather than the lines on screen. A viewport is less to
    /// answer, but it would have to be re-asked on every scroll, and the answer is anchored in
    /// marks that follow edits — so one question per quiet moment is both less traffic and
    /// less bookkeeping.
    fn pull_hints(&mut self, buffer_id: BufferId, ctx: &mut dyn ExecutionContext) {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return;
        };
        // The very end of the text, not the start of its last line: a file with no trailing
        // newline has no phantom line after it, so `len_lines` names a line with content on
        // it and everything after that point would be outside the request.
        let (end, asked_at) = {
            let buffer = buffer_arc.read();
            let text = buffer.rope.slice(..);
            (position::char_to_position(text, text.len_chars()), buffer.history.mutation_epoch())
        };
        let uri = tracked.uri.clone();
        let servers: Vec<ServerKey> = tracked.servers.clone();
        let dispatch = ctx.dispatch().clone();
        for attached in servers {
            if !self.offers(&attached, Feature::InlayHint) {
                continue;
            }
            if let Some(previous) = self.in_flight_hints.remove(&(attached.clone(), buffer_id)) {
                self.servers.cancel(&attached, previous);
            }
            let asked_id = self.servers.next_request_id();
            let dispatch = dispatch.clone();
            let server = attached.clone();
            let params = serde_json::json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": end.line, "character": end.character },
                },
            });
            let sent = self.servers.request(
                &attached,
                asked_id,
                "textDocument/inlayHint",
                params,
                // Dispatched whatever comes back, so the request stops counting as in flight
                // even when it failed. What a failure must not do is clear the hints.
                Box::new(move |answer| {
                    dispatch.dispatch_event::<HintsResolved>(ResolvedHints {
                        buffer_id,
                        server,
                        id: asked_id,
                        asked_at,
                        hints: answer.ok().map(|result| from_wire(&result)),
                    });
                }),
            );
            if !sent {
                continue;
            }
            self.in_flight_hints.insert((attached, buffer_id), asked_id);
        }
    }

    pub(crate) fn on_hints_resolved(
        &mut self,
        resolved: &ResolvedHints,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.anchor_hints(resolved, ctx.buffers())
    }

    /// Anchors a server's hints in the buffer, replacing whatever it said last time.
    fn anchor_hints(
        &mut self,
        resolved: &ResolvedHints,
        buffers: &keydo_core::buffer::store::BufferStore,
    ) -> PluginResult {
        let asking = (resolved.server.clone(), resolved.buffer_id);
        if self.in_flight_hints.get(&asking) == Some(&resolved.id) {
            self.in_flight_hints.remove(&asking);
        }
        let Some(hints) = &resolved.hints else {
            return Ok(());
        };
        let Some(buffer_arc) = buffers.get(resolved.buffer_id) else {
            return Ok(());
        };
        let mut buffer = buffer_arc.write();
        // Measured against text the buffer has moved on from. Dropped rather than remapped: the
        // next settle asks again, and a wrong hint is worse than a missing one.
        if buffer.history.mutation_epoch() != resolved.asked_at {
            return Ok(());
        }
        let rope = buffer.rope.clone();
        let text = rope.slice(..);
        let mut anchored = Vec::with_capacity(hints.len());
        for hint in hints {
            // A position the buffer no longer has: the answer describes text edited away
            // since it was asked for.
            let Some(char_idx) = position::position_to_char(text, hint.position) else {
                continue;
            };
            anchored.push((
                keydo_stdx::range::Range { start: char_idx, end: char_idx },
                Anchored { text: hint.text.clone(), server: resolved.server.clone() },
            ));
        }
        let tree = buffer.marks.get_mut::<Hints>();
        tree.retain(|_, hint| hint.server != resolved.server);
        tree.extend(anchored);
        Ok(())
    }
}

/// Draws this buffer's hints inside its lines.
pub struct InlayDecorationProvider;

impl DecorationProvider for InlayDecorationProvider {
    fn enabled(&self, cx: &DecorationContext) -> bool {
        cx.marks.get::<Hints>().is_some_and(|tree| !tree.is_empty())
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        let Some(tree) = cx.marks.get::<Hints>() else {
            return;
        };
        // `try_get` walks the dots, so `ui.virtual` and `ui` are already the fallbacks.
        let style = cx.theme.try_get("ui.virtual.inlay-hint").unwrap_or_else(|| {
            Style::new().fg(keydo_core::plugin::deps::ratatui::style::Color::DarkGray)
        });
        for mark in tree.iter() {
            let Some(hint) = tree.payload(mark.id) else {
                continue;
            };
            sink.inline_text(mark.range.start, hint.text.clone(), style, HINT_PRIORITY);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(line: usize, character: usize) -> Value {
        json!({ "line": line, "character": character })
    }

    /// A hint names a position, not a span, so nothing in a late answer says the text moved
    /// under it. Anchored anyway, every hint lands somewhere plausible and wrong.
    #[test]
    fn hints_measured_against_text_the_buffer_has_passed_are_dropped() {
        use keydo_core::buffer::core::Buffer;
        use keydo_core::buffer::store::BufferStore;
        use ropey::Rope;

        let buffers = std::sync::Arc::new(BufferStore::new());
        let buffer = Buffer::builder()
            .from_rope("test", Rope::from_str("let total = 1;\n"))
            .build()
            .expect("buffer");
        let buffer_id = buffer.id;
        let handle = buffers.insert(buffer);
        let epoch = buffers.get(buffer_id).expect("open").read().history.mutation_epoch();

        let server = ServerKey { name: "rust-analyzer".into(), root: "/w".into() };
        let hint =
            Hint { position: position::Position { line: 0, character: 9 }, text: ": i32".into() };
        let answered = |asked_at| ResolvedHints {
            buffer_id,
            server: server.clone(),
            id: 7,
            asked_at,
            hints: Some(vec![hint.clone()]),
        };

        let mut plugin = LspPlugin::default();
        plugin.anchor_hints(&answered(epoch + 1), &buffers).expect("handled");
        let held = buffers.get_from_handle(&handle);
        assert!(
            held.read().marks.get::<Hints>().is_none_or(|tree| tree.is_empty()),
            "an answer about text the buffer has moved past shows nothing"
        );

        plugin.anchor_hints(&answered(epoch), &buffers).expect("handled");
        let held = buffers.get_from_handle(&handle);
        let mut guard = held.write();
        assert_eq!(guard.marks.get_mut::<Hints>().iter().count(), 1, "and the current one does");
    }

    #[test]
    fn a_plain_label_is_read_with_the_padding_the_server_asked_for() {
        let result = json!([
            { "position": at(3, 9), "label": ": i32", "kind": 1 },
            { "position": at(4, 2), "label": "count:", "kind": 2, "paddingRight": true },
        ]);

        let hints = from_wire(&result);

        assert_eq!(hints.len(), 2);
        assert_eq!(hints[0].text, ": i32");
        assert_eq!(hints[0].position.line, 3);
        assert_eq!(hints[1].text, "count: ", "a trailing space, because it was asked for");
    }

    /// The parts exist so each piece can carry a location to jump to. Nothing here jumps, so
    /// they are read for the text they spell out.
    #[test]
    fn a_label_in_parts_is_joined_into_what_it_reads_as() {
        let result = json!([{
            "position": at(1, 1),
            "label": [
                { "value": ": " },
                { "value": "Vec", "location": { "uri": "file:///v.rs" } },
                { "value": "<i32>" },
            ],
        }]);

        assert_eq!(from_wire(&result)[0].text, ": Vec<i32>");
    }

    #[test]
    fn padding_on_both_sides_is_kept_on_both_sides() {
        let result = json!([{
            "position": at(0, 0),
            "label": "x",
            "paddingLeft": true,
            "paddingRight": true,
        }]);

        assert_eq!(from_wire(&result)[0].text, " x ");
    }

    /// Servers pad their own labels too. A hint that is only whitespace is not a hint, and one
    /// carrying its own would be drawn double-spaced.
    #[test]
    fn a_label_that_says_nothing_is_not_a_hint() {
        let result = json!([
            { "position": at(0, 0), "label": "   " },
            { "position": at(0, 1), "label": "" },
            { "position": at(0, 2), "label": [] },
        ]);

        assert!(from_wire(&result).is_empty());
    }

    #[test]
    fn a_server_with_nothing_to_add_is_not_an_error() {
        assert!(from_wire(&Value::Null).is_empty());
        assert!(from_wire(&json!([])).is_empty());
    }

    /// One unreadable hint does not cost the rest.
    #[test]
    fn an_unreadable_hint_is_dropped_rather_than_losing_the_others() {
        let result = json!([
            { "position": at(0, 0), "label": ": i32" },
            { "label": "no position" },
            { "position": at(2, 0), "label": 42 },
            { "position": at(3, 0), "label": ": bool" },
        ]);

        let hints = from_wire(&result);

        assert_eq!(hints.len(), 2);
        assert_eq!(hints[1].text, ": bool");
    }
}
