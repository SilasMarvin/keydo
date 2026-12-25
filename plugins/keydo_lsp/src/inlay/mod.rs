//! Inlay hints: the types and parameter names a server can see but the file does not say.
//!
//! A hint is inline text, so it is a layout that every movement measures, and it is held in a
//! mark so it moves with the text until the next answer replaces it.

use gen_lsp_types::InlayHint;
use gen_lsp_types::InlayHintKind;
use gen_lsp_types::InlayHintParams;
use gen_lsp_types::InlayHintRequest;
use gen_lsp_types::Label;
use gen_lsp_types::Position;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::Tendril;
use keydo_core::buffer::store::BufferReads;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::theme::ui;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::document::formatter::TextFormat;
use keydo_core::tui::widget::document::layout::LayoutProvider;
use keydo_core::tui::widget::document::layout::LayoutSink;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_stdx::range::Range;
use keydo_types::BufferId;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::decode;
use crate::wire::position;

/// A server said the hints it gave may be out of date, as after an edit to another file.
pub struct HintsStale;

impl Event for HintsStale {
    type Payload = StaleHints;
    type Scope = Global;
}

pub struct StaleHints {
    pub server: ServerKey,
}

/// A server answered an inlay hint request.
pub struct HintsResolved;

impl Event for HintsResolved {
    type Payload = ResolvedHints;
    type Scope = Global;
}

pub struct ResolvedHints {
    pub buffer_id: BufferId,
    pub server: ServerKey,
    /// Which request this answers; an answer to any but the one in flight is dropped.
    pub id: i64,
    /// The buffer's version when asked; hints measured against any other are dropped.
    pub asked_at: u64,
    /// `None` when the server did not answer, which leaves its last hints alone; an empty list
    /// clears them.
    pub hints: Option<Vec<Hint>>,
}

/// One hint, as it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub position: Position,
    /// Including the padding the server asked for.
    pub text: String,
    /// Which neighbour the hint stays with when text is typed at it: a parameter name with the
    /// argument after it, a type with the name before it.
    pub stays_with: Assoc,
}

/// A hint anchored in the buffer. The mark carries the position; this carries the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchored {
    pub text: Tendril,
    /// The server that said it, so one server's answer replaces only its own hints.
    pub server: ServerKey,
}

pub struct Hints;

impl MarkNamespace for Hints {
    const NAME: &'static str = "lsp.inlay_hints";
    type Payload = Anchored;
}

/// The hints out of a `textDocument/inlayHint` answer, or `None` when it is not a list of them.
pub fn from_wire(result: Value) -> Option<Vec<Hint>> {
    Some(decode::items(result)?.into_iter().filter_map(hint_of).collect())
}

fn hint_of(hint: InlayHint) -> Option<Hint> {
    let text = match hint.label {
        Label::String(text) => text,
        Label::InlayHintLabelPartList(parts) => parts.into_iter().map(|part| part.value).collect(),
    };
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let left = hint.padding_left.unwrap_or(false);
    let right = hint.padding_right.unwrap_or(false);
    // With no kind, a hint padded only on the right reads like a parameter.
    let parameter = match hint.kind {
        Some(kind) => kind == InlayHintKind::Parameter,
        None => right && !left,
    };
    Some(Hint {
        position: hint.position,
        text: format!("{}{text}{}", if left { " " } else { "" }, if right { " " } else { "" }),
        stays_with: if parameter { Assoc::Before } else { Assoc::After },
    })
}

impl LspPlugin {
    /// Asks every server that offers them for each stale buffer's hints.
    pub(crate) fn pull_due_hints(&mut self, ctx: &mut CtxMut<'_, Global>) {
        let dispatch = ctx.dispatch().clone();
        for buffer_id in std::mem::take(&mut self.stale_hints) {
            self.pull_hints(buffer_id, ctx.buffers(), &dispatch);
        }
    }

    /// Asks for the whole file, so a scroll needs no new question.
    fn pull_hints(&mut self, buffer_id: BufferId, buffers: &BufferReads, dispatch: &DispatchBus) {
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let Some(buffer_arc) = buffers.get(buffer_id) else {
            return;
        };
        let (rope, asked_at) = {
            let buffer = buffer_arc.read();
            (buffer.rope().clone(), buffer.history().mutation_epoch())
        };
        // An edit the servers have not been told of yet; telling them marks this due again.
        if !self.servers_hold(&tracked.path, &rope) {
            self.stale_hints.insert(buffer_id);
            return;
        }
        // The end of the text itself: without a trailing newline the last line has content.
        let end = position::char_to_position(rope.slice(..), rope.len_chars());
        let text_document = tracked.document();
        let servers = tracked.servers.clone();
        for attached in servers {
            if !self.server_offers(&attached, InlayHintRequest::FEATURE) {
                continue;
            }
            if let Some(previous) = self.in_flight_hints.remove(&(attached.clone(), buffer_id)) {
                self.servers.cancel(&attached, previous);
            }
            let asked_id = self.servers.next_request_id();
            let dispatch = dispatch.clone();
            let server = attached.clone();
            let params = InlayHintParams {
                text_document: text_document.clone(),
                range: gen_lsp_types::Range { start: Position::new(0, 0), end },
                work_done_progress_params: WorkDoneProgressParams::default(),
            };
            self.servers.request::<InlayHintRequest>(
                &attached,
                asked_id,
                &params,
                // Dispatched even on failure, so the request stops counting as in flight.
                Box::new(move |answer| {
                    dispatch.dispatch_event::<HintsResolved>(ResolvedHints {
                        buffer_id,
                        server,
                        id: asked_id,
                        asked_at,
                        hints: answer.ok().and_then(from_wire),
                    });
                }),
            );
            self.in_flight_hints.insert((attached, buffer_id), asked_id);
        }
    }

    pub(crate) fn on_hints_resolved(
        &mut self,
        resolved: &ResolvedHints,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.anchor_hints(resolved, ctx.buffers())
    }

    /// Anchors a server's hints in the buffer, replacing whatever it said last time.
    fn anchor_hints(
        &mut self,
        resolved: &ResolvedHints,
        buffers: &BufferReads,
    ) -> anyhow::Result<()> {
        let asking = (resolved.server.clone(), resolved.buffer_id);
        if self.in_flight_hints.get(&asking) != Some(&resolved.id) {
            return Ok(());
        }
        self.in_flight_hints.remove(&asking);
        let Some(hints) = &resolved.hints else {
            return Ok(());
        };
        let Some(buffer_arc) = buffers.get(resolved.buffer_id) else {
            return Ok(());
        };
        let mut buffer = buffer_arc.write();
        // Stale: the next settle asks again, and a wrong hint is worse than none.
        if buffer.history().mutation_epoch() != resolved.asked_at {
            return Ok(());
        }
        let rope = buffer.rope().clone();
        let text = rope.slice(..);
        let mut anchored = Vec::with_capacity(hints.len());
        for hint in hints {
            let Some(char_idx) = position::position_to_char(text, hint.position) else {
                continue;
            };
            anchored.push((
                Range { start: char_idx, end: char_idx },
                MarkOptions::new().with_start_assoc(hint.stays_with),
                Anchored { text: hint.text.as_str().into(), server: resolved.server.clone() },
            ));
        }
        let tree = buffer.marks_mut().get_mut::<Hints>();
        tree.retain(|_, hint| hint.server != resolved.server);
        tree.extend_with(anchored);
        Ok(())
    }

    /// Clears `attached`'s hints from the buffers it was attached to.
    pub(crate) fn drop_hints_of(&self, attached: &ServerKey, buffers: &BufferReads) {
        for (buffer_id, tracked) in &self.tracked {
            if !tracked.servers.contains(attached) {
                continue;
            }
            if let Some(buffer_arc) = buffers.get(*buffer_id) {
                let mut buffer = buffer_arc.write();
                buffer.marks_mut().get_mut::<Hints>().retain(|_, hint| hint.server != *attached);
            }
        }
    }

    /// Asks again for every buffer a server that called its hints stale is attached to.
    pub(crate) fn on_hints_stale(
        &mut self,
        stale: &StaleHints,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let attached = &stale.server;
        let holding = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.servers.contains(attached))
            .map(|(buffer_id, _)| *buffer_id);
        self.stale_hints.extend(holding);
        self.settling.arm(ctx.dispatch());
        Ok(())
    }
}

/// This buffer's hints, inside its lines.
pub struct InlayLayout;

impl LayoutProvider for InlayLayout {
    fn enabled(&self, ctx: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        ctx.config().editor.inlay_hints
            && doc.marks.get::<Hints>().is_some_and(|tree| !tree.is_empty())
    }

    fn layout(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        _: &TextFormat,
        sink: &mut LayoutSink,
    ) {
        let Some(tree) = doc.marks.get::<Hints>() else {
            return;
        };
        let style = ui::VIRTUAL_INLAY_HINT;
        let everywhere = Range { start: 0, end: doc.text.len_chars() + 1 };
        for (mark, hint) in tree.overlapping_with(everywhere) {
            sink.inline_text(mark.range.start, hint.text.clone(), style);
        }
    }
}

#[cfg(test)]
mod tests;
