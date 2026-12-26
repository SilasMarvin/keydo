//! Semantic tokens: what a server knows each name in a file to be, drawn into syntax highlighting.
//!
//! Each token is a mark naming a theme scope, so it moves with the text until the next answer
//! replaces it; the syntax layer decides where a token overrides tree-sitter.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use gen_lsp_types::PartialResultParams;
use gen_lsp_types::Position;
use gen_lsp_types::SemanticTokensDeltaParams;
use gen_lsp_types::SemanticTokensDeltaRequest;
use gen_lsp_types::SemanticTokensParams;
use gen_lsp_types::SemanticTokensRangeParams;
use gen_lsp_types::SemanticTokensRangeRequest;
use gen_lsp_types::SemanticTokensRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::buffer::store::BufferReads;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::mark::WhenErased;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_stdx::range::Range;
use keydo_types::BufferId;

use crate::LspPlugin;
use crate::config::tokens::Legend;
use crate::config::tokens::Scope;
use crate::config::tokens::TokenRules;
use crate::semantic::decode::Outcome;
use crate::semantic::decode::outcome_of;
use crate::servers::Answer;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::TokensOffer;
use crate::wire::capabilities::TokensRequest;
use crate::wire::position;

pub mod decode;

const TOKEN_PRIORITY: i32 = 100;

/// What a server offers: its legend read through its rules, and how to ask.
#[derive(Debug, Clone)]
pub struct Offer {
    pub legend: Arc<Legend>,
    pub request: TokensRequest,
}

impl Offer {
    pub fn read(offer: &TokensOffer, rules: &TokenRules) -> Self {
        Self { legend: Arc::new(Legend::read(&offer.legend, rules)), request: offer.request }
    }
}

/// Where every buffer's tokens stand.
#[derive(Default)]
pub struct State {
    /// Buffers whose tokens are out of date, asked for when the editing stops.
    stale: HashSet<BufferId>,
    /// The server colouring each buffer, and where its tokens stand.
    by_buffer: HashMap<BufferId, TokenState>,
    /// What each server that offers tokens offers.
    offers: HashMap<ServerKey, Offer>,
}

impl State {
    /// Marks `buffer_id`'s tokens to be asked for at the next quiet moment.
    pub fn due(&mut self, buffer_id: BufferId) {
        self.stale.insert(buffer_id);
    }

    /// Whether any buffer's tokens are waiting to be asked for.
    pub fn any_due(&self) -> bool {
        !self.stale.is_empty()
    }

    /// Forgets everything `server` said, once its buffers are handed on.
    pub fn forget_server(&mut self, server: &ServerKey) {
        self.offers.remove(server);
        self.by_buffer.retain(|_, state| state.owner != *server);
    }
}

/// A server said the tokens it gave may be out of date.
pub struct TokensStale;

impl Event for TokensStale {
    type Payload = StaleTokens;
    type Scope = Global;
}

pub struct StaleTokens {
    pub server: ServerKey,
}

/// A server answered a semantic tokens request.
pub struct TokensResolved;

impl Event for TokensResolved {
    type Payload = ResolvedTokens;
    type Scope = Global;
}

pub struct ResolvedTokens {
    pub buffer_id: BufferId,
    pub server: ServerKey,
    /// Which request this answers; an answer to any but the one in flight is dropped.
    pub id: i64,
    /// The buffer's version when asked; tokens measured against any other are dropped.
    pub asked_at: u64,
    pub outcome: Outcome,
}

/// The last answer a server gave for a buffer, which its next delta edits.
struct Previous {
    result_id: String,
    data: Arc<Vec<u32>>,
}

/// The server colouring one buffer, and where its tokens stand.
pub struct TokenState {
    owner: ServerKey,
    /// The request out for tokens, if one is.
    in_flight: Option<i64>,
    /// The owner's last answer, which its next delta edits.
    previous: Option<Previous>,
    /// The version the tokens were last asked again at after the owner refused.
    retried_at: Option<u64>,
    /// The tokens drawn are another server's, kept until this one answers.
    inherited: bool,
}

impl TokenState {
    fn new(owner: ServerKey, inherited: bool) -> Self {
        Self { owner, in_flight: None, previous: None, retried_at: None, inherited }
    }
}

/// Every token in a buffer, from the one server drawing it.
pub(crate) struct Tokens;

impl MarkNamespace for Tokens {
    const NAME: &'static str = "keydo_lsp.semantic_tokens";

    type Payload = Scope;

    fn defaults() -> MarkOptions {
        // A word typed at either end is taken in, so a name being typed keeps one colour. A name
        // replaced in one edit, as by a rename, has the syntax colour until the next answer.
        // The next answer replaces every token, so undo need not bring them back.
        MarkOptions::new()
            .with_start_assoc(Assoc::BeforeWord)
            .with_end_assoc(Assoc::AfterWord)
            .with_when_erased(WhenErased::Remove)
    }
}

impl LspPlugin {
    /// Reads what `server` offers through the rules its configuration gives.
    pub(crate) fn learn_token_offer(
        &mut self,
        server: &ServerKey,
        offer: Option<&TokensOffer>,
        runtime: &GlobalRuntime,
    ) {
        let Some(offer) = offer else {
            self.tokens.offers.remove(server);
            return;
        };
        let configured =
            crate::config::server(runtime, &server.name).map(|config| &config.semantic_tokens);
        let offer = match configured {
            Some(rules) => Offer::read(offer, rules),
            None => Offer::read(offer, &TokenRules::default()),
        };
        self.tokens.offers.insert(server.clone(), offer);
    }

    /// The server that colours `buffer_id`: the first attached, in configured order, that has
    /// said what it can do and offers tokens.
    fn token_server(&self, buffer_id: BufferId) -> Option<(ServerKey, Offer)> {
        let tracked = self.tracked.get(&buffer_id)?;
        tracked.servers.iter().find_map(|attached| {
            let offer = self.tokens.offers.get(attached)?.clone();
            Some((attached.clone(), offer))
        })
    }

    /// Asks each stale buffer's server for its tokens.
    pub(crate) fn pull_due_tokens(&mut self, ctx: &mut CtxMut<'_, Global>) {
        let dispatch = ctx.dispatch().clone();
        for buffer_id in std::mem::take(&mut self.tokens.stale) {
            self.pull_tokens(buffer_id, ctx.buffers(), &dispatch);
        }
    }

    /// Asks the server that colours `buffer_id` for its tokens. A server taking over leaves the
    /// tokens drawn until it answers; with no server left, they are cleared.
    fn pull_tokens(&mut self, buffer_id: BufferId, buffers: &BufferReads, dispatch: &DispatchBus) {
        let Some(buffer_arc) = buffers.get(buffer_id) else {
            return;
        };
        let serving = self.token_server(buffer_id);
        let handed_over =
            self.tokens.by_buffer.get(&buffer_id).is_some_and(|state| {
                serving.as_ref().is_none_or(|(server, _)| *server != state.owner)
            });
        if handed_over
            && let Some(old) = self.tokens.by_buffer.remove(&buffer_id)
            && let Some(asked) = old.in_flight
        {
            self.servers.cancel(&old.owner, asked);
        }
        let Some((server, offer)) = serving else {
            buffer_arc.write().marks_mut().get_mut::<Tokens>().clear();
            return;
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return;
        };
        let (rope, asked_at, drawn) = {
            let buffer = buffer_arc.read();
            let drawn = buffer.marks().get::<Tokens>().is_some_and(|tree| !tree.is_empty());
            (buffer.rope().clone(), buffer.history().mutation_epoch(), drawn)
        };
        // An edit the servers have not been told of yet; telling them marks this due again.
        if !self.servers_hold(&tracked.path, &rope) {
            self.tokens.stale.insert(buffer_id);
            return;
        }
        let text_document = tracked.document();
        let state = self
            .tokens
            .by_buffer
            .entry(buffer_id)
            .or_insert_with(|| TokenState::new(server.clone(), drawn));
        if let Some(asked) = state.in_flight.take() {
            self.servers.cancel(&server, asked);
        }
        let id = self.servers.next_request_id();
        let delta = matches!(offer.request, TokensRequest::Full { delta: true });
        let previous = state.previous.as_ref().filter(|_| delta);
        let base = previous.map(|previous| Arc::clone(&previous.data));
        let legend = Arc::clone(&offer.legend);
        let dispatch = dispatch.clone();
        let answered_by = server.clone();
        let whole = gen_lsp_types::Range {
            start: Position { line: 0, character: 0 },
            end: position::char_to_position(rope.slice(..), rope.len_chars()),
        };
        // Dispatched even on failure, so the request stops counting as in flight.
        let reply = Box::new(move |answer: Answer| {
            let outcome =
                outcome_of(answer, base.as_deref().map(Vec::as_slice), &legend, rope.slice(..));
            dispatch.dispatch_event::<TokensResolved>(ResolvedTokens {
                buffer_id,
                server: answered_by,
                id,
                asked_at,
                outcome,
            });
        });
        let (work_done_progress_params, partial_result_params) =
            (WorkDoneProgressParams::default(), PartialResultParams::default());
        match (offer.request, previous) {
            (TokensRequest::Full { .. }, Some(previous)) => {
                let params = SemanticTokensDeltaParams {
                    text_document,
                    previous_result_id: previous.result_id.clone(),
                    work_done_progress_params,
                    partial_result_params,
                };
                self.servers.request::<SemanticTokensDeltaRequest>(&server, id, &params, reply);
            }
            (TokensRequest::Full { .. }, None) => {
                let params = SemanticTokensParams {
                    text_document,
                    work_done_progress_params,
                    partial_result_params,
                };
                self.servers.request::<SemanticTokensRequest>(&server, id, &params, reply);
            }
            (TokensRequest::Range, _) => {
                let params = SemanticTokensRangeParams {
                    text_document,
                    range: whole,
                    work_done_progress_params,
                    partial_result_params,
                };
                self.servers.request::<SemanticTokensRangeRequest>(&server, id, &params, reply);
            }
        }
        state.in_flight = Some(id);
    }

    pub(crate) fn on_tokens_resolved(
        &mut self,
        resolved: &ResolvedTokens,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.take_tokens(resolved, ctx.buffers());
        if self.tokens.any_due() {
            self.settling.arm(ctx.dispatch());
        }
        Ok(())
    }

    /// Holds on to an answer and, if it describes the text as it is, draws it.
    fn take_tokens(&mut self, resolved: &ResolvedTokens, buffers: &BufferReads) {
        let Some(state) = self.tokens.by_buffer.get_mut(&resolved.buffer_id) else {
            return;
        };
        if state.owner != resolved.server || state.in_flight != Some(resolved.id) {
            return;
        }
        state.in_flight = None;
        let Some(buffer_arc) = buffers.get(resolved.buffer_id) else {
            return;
        };
        let current = buffer_arc.read().history().mutation_epoch() == resolved.asked_at;
        match &resolved.outcome {
            Outcome::Tokens { result_id, data, tokens } => {
                // A late answer is still what the server will take the next delta against.
                state.previous = result_id.as_ref().map(|result_id| Previous {
                    result_id: result_id.clone(),
                    data: Arc::clone(data),
                });
                // The edit since made the buffer stale, so a fresh question is already due.
                if !current {
                    return;
                }
                state.inherited = false;
                let anchored =
                    tokens.iter().map(|token| (token.range, Tokens::defaults(), token.scope));
                buffer_arc.write().marks_mut().get_mut::<Tokens>().replace_all_with(anchored);
            }
            Outcome::Unfit => {
                state.previous = None;
                self.tokens.stale.insert(resolved.buffer_id);
            }
            Outcome::Failed { retry } => {
                // Once per version, so a server that always refuses cannot keep it asking.
                if *retry
                    && current
                    && state.retried_at.replace(resolved.asked_at) != Some(resolved.asked_at)
                {
                    self.tokens.stale.insert(resolved.buffer_id);
                } else if std::mem::take(&mut state.inherited) {
                    buffer_arc.write().marks_mut().get_mut::<Tokens>().clear();
                }
            }
        }
    }

    /// Hands every buffer `server` coloured to whichever server is next in line, drawing its
    /// tokens until then.
    pub(crate) fn drop_tokens_of(&mut self, server: &ServerKey) {
        let drawn: Vec<BufferId> = self
            .tokens
            .by_buffer
            .iter()
            .filter(|(_, state)| state.owner == *server)
            .map(|(buffer_id, _)| *buffer_id)
            .collect();
        for buffer_id in drawn {
            let state = self.tokens.by_buffer.remove(&buffer_id);
            if let Some(asked) = state.and_then(|state| state.in_flight) {
                self.servers.cancel(server, asked);
            }
            self.tokens.stale.insert(buffer_id);
        }
        self.tokens.offers.remove(server);
    }

    /// Forgets a closed buffer's tokens; its marks went with it.
    pub(crate) fn forget_tokens(&mut self, buffer_id: BufferId) {
        self.tokens.stale.remove(&buffer_id);
        if let Some(state) = self.tokens.by_buffer.remove(&buffer_id)
            && let Some(asked) = state.in_flight
        {
            self.servers.cancel(&state.owner, asked);
        }
    }

    /// Marks every buffer `server` colours to be asked again.
    fn mark_stale_by(&mut self, server: &ServerKey) {
        let coloured = self
            .tokens
            .by_buffer
            .iter()
            .filter(|(_, state)| state.owner == *server)
            .map(|(buffer_id, _)| *buffer_id);
        self.tokens.stale.extend(coloured);
    }

    pub(crate) fn on_tokens_stale(
        &mut self,
        stale: &StaleTokens,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        self.mark_stale_by(&stale.server);
        self.settling.arm(ctx.dispatch());
        Ok(())
    }
}

/// Draws each buffer's tokens into its syntax highlighting.
pub struct TokenDecoration;

impl DecorationProvider for TokenDecoration {
    fn enabled(&self, _: Ctx<'_, Global>, doc: DocumentView<'_>) -> bool {
        doc.marks.get::<Tokens>().is_some_and(|tree| !tree.is_empty())
    }

    fn decorate(
        &self,
        _: Ctx<'_, Global>,
        doc: DocumentView<'_>,
        visible: &Visible,
        sink: &mut DecorationSink,
    ) {
        let Some(tree) = doc.marks.get::<Tokens>() else {
            return;
        };
        let last_line = doc.text.len_lines().saturating_sub(1);
        let start = doc.text.line_to_char(visible.lines.start.min(last_line));
        let end = match visible.lines.end {
            line if line < doc.text.len_lines() => doc.text.line_to_char(line),
            _ => doc.text.len_chars(),
        };
        for (mark, scope) in tree.overlapping_with(Range { start, end }) {
            let range = mark.range.start..mark.range.end;
            sink.scope_highlight(range, scope.id, scope.merge, TOKEN_PRIORITY);
        }
    }
}

#[cfg(test)]
mod tests;
