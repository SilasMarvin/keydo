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
use keydo_core::buffer::BufferId;
use keydo_core::buffer::store::BufferReads;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::Visible;
use keydo_core::tui::widget::document::provider::DocumentView;
use keydo_stdx::range::Range;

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
        // A word typed at either end is taken in, so a name being typed keeps one colour.
        // The next answer replaces every token, so history need not keep them.
        MarkOptions::new()
            .with_start_assoc(Assoc::BeforeWord)
            .with_end_assoc(Assoc::AfterWord)
            .with_invalidate(true)
            .with_undo_restore(false)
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
            if mark.is_valid() {
                let range = mark.range.start..mark.range.end;
                sink.scope_highlight(range, scope.id, scope.merge, TOKEN_PRIORITY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use keydo_core::buffer::core::Buffer;
    use keydo_core::syntax::LanguageRegistry;
    use keydo_core::syntax::scope::ScopeId;
    use keydo_core::transaction::Transaction;
    use keydo_core::tui::widget::document::decoration::ScopeMerge;
    use ropey::Rope;

    use super::*;
    use crate::Held;
    use crate::semantic::decode::Token;
    use crate::semantic::decode::tests::legend;
    use crate::tests::key;
    use crate::tests::track;

    /// A plugin tracking one buffer against `servers`, all of which offer tokens.
    struct Fixture {
        plugin: LspPlugin,
        buffers: BufferReads,
        buffer_id: BufferId,
    }

    fn offer(delta: bool) -> Offer {
        Offer {
            legend: Arc::new(legend(&["variable", "keyword"])),
            request: TokensRequest::Full { delta },
        }
    }

    fn fixture(text: &str, servers: &[ServerKey]) -> Fixture {
        let buffer =
            Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer");
        let buffer_id = buffer.id();
        let buffers = crate::tests::reads_holding(buffer);
        let mut plugin = LspPlugin::default();
        track(&mut plugin, buffer_id, "/work/a.lean", servers.to_vec());
        plugin.sent.insert("/work/a.lean".into(), Held { text: Rope::from_str(text), version: 0 });
        for server in servers {
            plugin.tokens.offers.insert(server.clone(), offer(true));
        }
        Fixture { plugin, buffers, buffer_id }
    }

    impl Fixture {
        fn epoch(&self) -> u64 {
            self.buffers.get(self.buffer_id).expect("open").read().history().mutation_epoch()
        }

        /// `server`'s answer to request `id`, asked at `asked_at`: tokens over these char ranges.
        fn answer(&mut self, server: &ServerKey, id: i64, asked_at: u64, outcome: Outcome) {
            let state = self
                .plugin
                .tokens
                .by_buffer
                .entry(self.buffer_id)
                .or_insert_with(|| TokenState::new(server.clone(), false));
            assert_eq!(state.owner, *server, "only the owner answers");
            state.in_flight = Some(id);
            let resolved = ResolvedTokens {
                buffer_id: self.buffer_id,
                server: server.clone(),
                id,
                asked_at,
                outcome,
            };
            self.plugin.take_tokens(&resolved, &self.buffers);
        }

        fn tokens(&self, result_id: &str, ranges: &[(usize, usize)]) -> Outcome {
            Outcome::Tokens {
                result_id: Some(result_id.to_string()),
                data: Arc::default(),
                tokens: ranges
                    .iter()
                    .map(|&(start, end)| Token {
                        range: Range { start, end },
                        scope: Scope { id: ScopeId::intern("variable"), merge: ScopeMerge::Refine },
                    })
                    .collect(),
            }
        }

        /// Replaces `from..to` with `text`, as typing would.
        fn type_over(&self, from: usize, to: usize, text: &str) {
            let buffer = self.buffers.get(self.buffer_id).expect("open");
            let mut guard = buffer.write();
            let changes =
                Transaction::change(guard.rope(), [(from, to, Some(text.into()))].into_iter())
                    .changes()
                    .clone();
            let base = guard.history().mutation_epoch();
            guard.apply(&changes, base, &LanguageRegistry::default()).expect("applies");
        }

        /// The text each shown token covers, in document order.
        fn shown(&self) -> Vec<String> {
            let buffer = self.buffers.get(self.buffer_id).expect("open");
            let guard = buffer.read();
            let Some(tree) = guard.marks().get::<Tokens>() else { return Vec::new() };
            let everywhere = Range { start: 0, end: guard.rope().len_chars() + 1 };
            let mut shown: Vec<(usize, String)> = tree
                .overlapping_with(everywhere)
                .filter(|(mark, _)| mark.is_valid())
                .map(|(mark, _)| {
                    (
                        mark.range.start,
                        guard.rope().slice(mark.range.start..mark.range.end).to_string(),
                    )
                })
                .collect();
            shown.sort();
            shown.into_iter().map(|(_, text)| text).collect()
        }
    }

    #[test]
    fn a_word_typed_at_either_end_of_a_token_joins_it_and_a_space_does_not() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let tokens = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, tokens);

        fixture.type_over(3, 3, "b");
        assert_eq!(fixture.shown(), ["foob"]);
        fixture.type_over(0, 0, "x");
        assert_eq!(fixture.shown(), ["xfoob"]);
        fixture.type_over(5, 5, " ");
        assert_eq!(fixture.shown(), ["xfoob"], "a space after it is not part of the name");
        fixture.type_over(2, 3, "");
        assert_eq!(fixture.shown(), ["xfob"], "deleting inside shrinks it");
    }

    #[test]
    fn a_token_deleted_whole_is_gone() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let tokens = fixture.tokens("1", &[(0, 3), (4, 7)]);
        fixture.answer(&server, 1, epoch, tokens);

        fixture.type_over(0, 4, "");
        assert_eq!(fixture.shown(), ["bar"]);
    }

    #[test]
    fn a_late_answer_is_not_drawn_but_is_what_the_next_delta_edits() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let first = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, first);

        fixture.type_over(7, 7, "!");
        let late = fixture.tokens("22", &[(4, 7)]);
        fixture.answer(&server, 2, epoch, late);

        assert_eq!(fixture.shown(), ["foo"], "the last drawn answer stays");
        let state = &fixture.plugin.tokens.by_buffer[&fixture.buffer_id];
        assert_eq!(state.previous.as_ref().map(|previous| previous.result_id.as_str()), Some("22"));
    }

    #[test]
    fn an_answer_to_a_superseded_question_is_dropped() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let first = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, first);

        fixture.plugin.tokens.by_buffer.get_mut(&fixture.buffer_id).expect("owned").in_flight =
            Some(3);
        let superseded = ResolvedTokens {
            buffer_id: fixture.buffer_id,
            server: server.clone(),
            id: 2,
            asked_at: epoch,
            outcome: fixture.tokens("2", &[(4, 7)]),
        };
        fixture.plugin.take_tokens(&superseded, &fixture.buffers);

        assert_eq!(fixture.shown(), ["foo"]);
        assert_eq!(fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight, Some(3));
    }

    #[test]
    fn a_refusal_worth_retrying_asks_again_once_per_version() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();

        fixture.answer(&server, 1, epoch, Outcome::Failed { retry: true });
        assert!(fixture.plugin.tokens.stale.contains(&fixture.buffer_id));

        fixture.plugin.tokens.stale.clear();
        fixture.answer(&server, 2, epoch, Outcome::Failed { retry: true });
        assert!(fixture.plugin.tokens.stale.is_empty(), "not twice for the same text");

        fixture.answer(&server, 3, epoch, Outcome::Failed { retry: false });
        assert!(fixture.plugin.tokens.stale.is_empty());
    }

    #[test]
    fn unfit_edits_forget_the_base_and_ask_again() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let first = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, first);

        fixture.answer(&server, 2, epoch, Outcome::Unfit);

        assert!(fixture.plugin.tokens.by_buffer[&fixture.buffer_id].previous.is_none());
        assert!(fixture.plugin.tokens.stale.contains(&fixture.buffer_id));
        assert_eq!(fixture.shown(), ["foo"], "what is drawn stays until a full answer");
    }

    fn owner(fixture: &Fixture) -> Option<&ServerKey> {
        fixture.plugin.tokens.by_buffer.get(&fixture.buffer_id).map(|state| &state.owner)
    }

    #[test]
    fn the_first_server_in_order_draws_and_takes_over_when_it_arrives() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo bar\n", &[first.clone(), second.clone()]);
        fixture.plugin.tokens.offers.remove(&first);
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());

        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        assert_eq!(owner(&fixture), Some(&second));
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&second, 1, epoch, drawn);
        assert_eq!(fixture.shown(), ["foo"]);

        fixture.plugin.tokens.offers.insert(first.clone(), offer(false));
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);

        assert_eq!(owner(&fixture), Some(&first));
        assert!(fixture.plugin.tokens.by_buffer[&fixture.buffer_id].previous.is_none());
        assert_eq!(fixture.shown(), ["foo"], "drawn until the new server answers");
        let id = fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight.expect("asked");
        let taken_over = fixture.tokens("2", &[(4, 7)]);
        fixture.answer(&first, id, epoch, taken_over);
        assert_eq!(fixture.shown(), ["bar"]);
    }

    #[test]
    fn a_server_that_stops_hands_its_buffers_on() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo bar\n", &[first.clone(), second.clone()]);
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        let id = fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight.expect("asked");
        fixture.answer(&first, id, epoch, drawn);

        fixture.plugin.drop_tokens_of(&first);
        fixture.plugin.forget(&first);
        assert_eq!(fixture.shown(), ["foo"]);
        assert!(fixture.plugin.tokens.stale.contains(&fixture.buffer_id));

        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        assert_eq!(owner(&fixture), Some(&second));
    }

    #[test]
    fn a_server_that_cannot_answer_for_tokens_it_inherited_clears_them() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo bar\n", &[first.clone(), second.clone()]);
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        let epoch = fixture.epoch();
        let id = fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight.expect("asked");
        let drawn = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&first, id, epoch, drawn);

        fixture.plugin.drop_tokens_of(&first);
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        let id = fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight.expect("asked");
        fixture.answer(&second, id, epoch, Outcome::Failed { retry: false });

        assert!(fixture.shown().is_empty());
    }

    #[test]
    fn tokens_are_not_asked_for_text_the_servers_have_not_been_told_of() {
        let server = key("lean");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());

        fixture.type_over(3, 3, "d");
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);

        assert_eq!(owner(&fixture), None, "nothing asked");
        assert!(fixture.plugin.tokens.stale.contains(&fixture.buffer_id), "asked once told");
    }

    #[test]
    fn a_server_answering_only_ranges_is_asked_for_the_whole_document() {
        let server = key("lean");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let ranged = Offer { request: TokensRequest::Range, ..offer(true) };
        fixture.plugin.tokens.offers.insert(server.clone(), ranged);
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());

        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);

        assert!(fixture.plugin.tokens.by_buffer[&fixture.buffer_id].in_flight.is_some());
    }

    #[test]
    fn with_no_server_left_the_tokens_are_cleared() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let (buffers, dispatch) = (fixture.buffers.clone(), crate::tests::silent());
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, drawn);

        fixture.plugin.drop_tokens_of(&server);
        fixture.plugin.forget(&server);
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);

        assert!(fixture.shown().is_empty());
        assert_eq!(owner(&fixture), None);
    }

    #[test]
    fn a_refresh_asks_again_only_where_that_server_draws() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo\n", &[first.clone(), second.clone()]);
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&first, 1, epoch, drawn);

        fixture.plugin.mark_stale_by(&second);
        assert!(fixture.plugin.tokens.stale.is_empty());
        fixture.plugin.mark_stale_by(&first);
        assert!(fixture.plugin.tokens.stale.contains(&fixture.buffer_id));
    }

    #[test]
    fn a_word_typed_between_two_tokens_joins_both() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foobar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let tokens = fixture.tokens("1", &[(0, 3), (3, 6)]);
        fixture.answer(&server, 1, epoch, tokens);

        fixture.type_over(3, 3, "x");

        assert_eq!(fixture.shown(), ["foox", "xbar"], "the later token draws where they meet");
    }
}
