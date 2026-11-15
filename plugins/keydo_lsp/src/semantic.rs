//! Semantic tokens: what a server knows each name in a file to be, drawn into syntax highlighting.
//!
//! Each token is a mark naming a theme scope, so it moves with the text until the next answer
//! replaces it; the syntax layer decides where a token overrides tree-sitter.

use std::sync::Arc;

use gen_lsp_types::PartialResultParams;
use gen_lsp_types::SemanticTokensDeltaParams;
use gen_lsp_types::SemanticTokensDeltaRequest;
use gen_lsp_types::SemanticTokensLegend;
use gen_lsp_types::SemanticTokensParams;
use gen_lsp_types::SemanticTokensRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::store::BufferStore;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::mark::MarkNamespace;
use keydo_core::mark::MarkOptions;
use keydo_core::plugin::PluginResult;
use keydo_core::syntax::scope::ScopeId;
use keydo_core::transaction::Assoc;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::ScopeMerge;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Refine;
use keydo_core::tui::widget::document::decoration::ScopeMerge::Replace;
use keydo_stdx::range::Range;
use ropey::RopeSlice;
use serde::Deserialize;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::Answer;
use crate::servers::status::ServerKey;
use crate::wire::position;

const TOKEN_PRIORITY: i32 = 100;

/// Token types this client draws, the theme scope each is drawn as, and how it meets the
/// grammar's highlight. Types where tree-sitter does as well or better (comments, literals,
/// operators, punctuation) are left out, so a server's word on them never replaces the grammar's.
/// A broad claim refines what the grammar says; a definite one replaces it.
const SCOPES: &[(&str, &str, ScopeMerge)] = &[
    ("namespace", "namespace", Replace),
    ("type", "type", Replace),
    ("class", "type", Replace),
    ("struct", "type", Replace),
    ("interface", "type", Replace),
    ("typeAlias", "type", Replace),
    ("union", "type", Replace),
    ("enum", "type.enum", Replace),
    ("typeParameter", "type.parameter", Replace),
    ("parameter", "variable.parameter", Replace),
    ("variable", "variable", Refine),
    ("property", "variable.other.member", Replace),
    ("event", "variable.other.member", Replace),
    ("enumMember", "type.enum.variant", Replace),
    ("function", "function", Refine),
    ("method", "function.method", Replace),
    ("macro", "function.macro", Replace),
    ("keyword", "keyword", Refine),
    ("modifier", "keyword.storage.modifier", Refine),
    ("decorator", "attribute", Replace),
    ("attribute", "attribute", Replace),
    ("derive", "attribute", Replace),
    ("label", "label", Replace),
    ("builtinType", "type.builtin", Replace),
    ("selfKeyword", "variable.builtin", Replace),
    ("selfTypeKeyword", "type.builtin", Replace),
    ("lifetime", "label", Replace),
    ("const", "constant", Replace),
    ("constParameter", "constant", Replace),
    ("static", "constant", Replace),
    ("boolean", "constant.builtin.boolean", Replace),
    ("formatSpecifier", "string.special", Replace),
    ("leanSorryLike", "keyword.control.exception", Replace),
];

/// rust-analyzer's mark on `return`, `if`, `loop` and the like.
const CONTROL_FLOW: &str = "controlFlow";

/// rust-analyzer's mark on code inside another, such as a doc comment's example; the grammar
/// draws it as part of the outer text.
const INJECTED: &str = "injected";

/// The token types this client tells servers it understands.
pub fn token_types() -> Vec<String> {
    SCOPES.iter().map(|(name, ..)| (*name).to_string()).collect()
}

/// The token modifiers this client tells servers it understands.
pub fn token_modifiers() -> Vec<String> {
    vec![CONTROL_FLOW.to_string(), INJECTED.to_string()]
}

/// The scope a token is drawn as, and how it meets the grammar's highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub id: ScopeId,
    pub merge: ScopeMerge,
}

/// A server's legend, read into the scope each of its token types is drawn as.
#[derive(Debug, PartialEq, Eq)]
pub struct Legend {
    scopes: Vec<Option<Scope>>,
    /// The bit that marks a keyword as control flow, if the server has one.
    control_flow: Option<u32>,
    /// The bit that marks a token as inside other text, if the server has one.
    injected: Option<u32>,
    keyword: ScopeId,
    control_keyword: ScopeId,
}

impl Legend {
    pub fn read(legend: &SemanticTokensLegend) -> Self {
        let scopes = legend
            .token_types
            .iter()
            .map(|name| {
                let (_, scope, merge) = SCOPES.iter().find(|(known, ..)| known == name)?;
                Some(Scope { id: ScopeId::intern(scope), merge: *merge })
            })
            .collect();
        let bit = |modifier: &str| {
            legend
                .token_modifiers
                .iter()
                .position(|name| name == modifier)
                .and_then(|bit| u32::try_from(bit).ok())
                .filter(|bit| *bit < u32::BITS)
        };
        Self {
            scopes,
            control_flow: bit(CONTROL_FLOW),
            injected: bit(INJECTED),
            keyword: ScopeId::intern("keyword"),
            control_keyword: ScopeId::intern("keyword.control"),
        }
    }

    fn scope(&self, token_type: u32, modifiers: u32) -> Option<Scope> {
        let has = |bit: Option<u32>| bit.is_some_and(|bit| modifiers & (1 << bit) != 0);
        if has(self.injected) {
            return None;
        }
        let scope = (*self.scopes.get(token_type as usize)?)?;
        if has(self.control_flow) && scope.id == self.keyword {
            return Some(Scope { id: self.control_keyword, ..scope });
        }
        Some(scope)
    }
}

/// What a server offers: its legend, and whether it answers with edits to its last answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub legend: Arc<Legend>,
    pub delta: bool,
}

/// One token: the chars it covers and the scope it is drawn as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub range: Range,
    pub scope: Scope,
}

/// Reads the relative encoding against `text`, the exact text the answer describes. A token
/// whose type is not drawn, or that does not lie on its line, is left out.
pub fn decode(data: &[u32], legend: &Legend, text: RopeSlice) -> Vec<Token> {
    let mut tokens = Vec::with_capacity(data.len() / 5);
    let (mut line, mut start) = (0usize, 0usize);
    for [delta_line, delta_start, length, token_type, modifiers] in data.as_chunks::<5>().0 {
        if *delta_line > 0 {
            line += *delta_line as usize;
            start = 0;
        }
        start += *delta_start as usize;
        let Some(scope) = legend.scope(*token_type, *modifiers) else {
            continue;
        };
        if line >= text.len_lines() {
            break;
        }
        let line_units = position::line_len_utf16(text, line);
        let end = start + *length as usize;
        if *length == 0 || end > line_units {
            continue;
        }
        let line_start = text.char_to_utf16_cu(text.line_to_char(line));
        tokens.push(Token {
            range: Range {
                start: text.utf16_cu_to_char(line_start + start),
                end: text.utf16_cu_to_char(line_start + end),
            },
            scope,
        });
    }
    tokens
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edit {
    start: u32,
    delete_count: u32,
    #[serde(default)]
    data: Vec<u32>,
}

/// `previous` with a delta's edits applied, or `None` if they do not fit it.
fn apply_edits(previous: &[u32], mut edits: Vec<Edit>) -> Option<Vec<u32>> {
    edits.sort_by_key(|edit| edit.start);
    let mut data = previous.to_vec();
    let mut floor = 0;
    for edit in &edits {
        let end = edit.start.checked_add(edit.delete_count)? as usize;
        if (edit.start as usize) < floor || end > previous.len() {
            return None;
        }
        floor = end;
    }
    // From the back, so each edit's indices still describe `previous`.
    for edit in edits.iter().rev() {
        let start = edit.start as usize;
        data.splice(start..start + edit.delete_count as usize, edit.data.iter().copied());
    }
    Some(data)
}

/// What a `full` or `full/delta` answer amounts to, read on the server's task.
pub enum Outcome {
    Tokens {
        /// What the next delta is asked against, when the server gave it a name.
        result_id: Option<String>,
        data: Arc<Vec<u32>>,
        tokens: Vec<Token>,
    },
    /// Edits that do not fit the answer they were said to be edits to.
    Unfit,
    Failed {
        retry: bool,
    },
}

fn outcome_of(
    answer: Answer,
    previous: Option<&[u32]>,
    legend: &Legend,
    text: RopeSlice,
) -> Outcome {
    let mut result = match answer {
        Ok(result) => result,
        Err(failed) => return Outcome::Failed { retry: failed.worth_asking_again() },
    };
    if result.is_null() {
        return Outcome::Tokens { result_id: None, data: Arc::default(), tokens: Vec::new() };
    }
    let result_id = result.get("resultId").and_then(Value::as_str).map(str::to_string);
    let data = if let Some(edits) = result.get_mut("edits").map(Value::take) {
        let Some(previous) = previous else {
            return Outcome::Unfit;
        };
        match Vec::<Edit>::deserialize(edits).ok().and_then(|edits| apply_edits(previous, edits)) {
            Some(data) => data,
            None => return Outcome::Unfit,
        }
    } else {
        match result.get_mut("data").map(Value::take).map(Vec::<u32>::deserialize) {
            Some(Ok(data)) => data,
            _ => return Outcome::Failed { retry: false },
        }
    };
    let tokens = decode(&data, legend, text);
    Outcome::Tokens { result_id, data: Arc::new(data), tokens }
}

/// A server said the tokens it gave may be out of date.
pub struct TokensStale;

impl KeydoEvent for TokensStale {
    type Payload = StaleTokens;
}

pub struct StaleTokens {
    pub server: ServerKey,
}

/// A server answered a semantic tokens request.
pub struct TokensResolved;

impl KeydoEvent for TokensResolved {
    type Payload = ResolvedTokens;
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
}

impl TokenState {
    fn new(owner: ServerKey) -> Self {
        Self { owner, in_flight: None, previous: None, retried_at: None }
    }

    pub fn owner(&self) -> &ServerKey {
        &self.owner
    }
}

/// Every token in a buffer, from the one server drawing it.
pub struct Tokens;

impl MarkNamespace for Tokens {
    const NAME: &'static str = "keydo_lsp.semantic_tokens";

    type Payload = Scope;

    fn defaults() -> MarkOptions {
        // A word typed at either end is taken in, so a name being typed keeps one colour.
        MarkOptions {
            start_assoc: Assoc::BeforeWord,
            end_assoc: Assoc::AfterWord,
            invalidate: true,
            // The next answer replaces every token; history need not keep them.
            undo_restore: false,
        }
    }
}

impl LspPlugin {
    /// The server that colours `buffer_id`: the first attached, in configured order, that has
    /// said what it can do and offers tokens.
    fn token_server(&self, buffer_id: BufferId) -> Option<(ServerKey, Offer)> {
        let tracked = self.tracked.get(&buffer_id)?;
        tracked.servers.iter().find_map(|attached| {
            let offer = self.capabilities.get(attached)?.semantic_tokens.clone()?;
            Some((attached.clone(), offer))
        })
    }

    /// Asks each stale buffer's server for its tokens.
    pub(crate) fn pull_due_tokens(&mut self, ctx: &mut dyn ExecutionContext) {
        let dispatch = ctx.dispatch().clone();
        for buffer_id in std::mem::take(&mut self.stale_tokens) {
            self.pull_tokens(buffer_id, ctx.buffers(), &dispatch);
        }
    }

    /// Asks the server that colours `buffer_id` for its tokens. A server taking over leaves the
    /// tokens drawn until it answers; with no server left, they are cleared.
    fn pull_tokens(&mut self, buffer_id: BufferId, buffers: &BufferStore, dispatch: &DispatchBus) {
        let Some(buffer_arc) = buffers.get(buffer_id) else {
            return;
        };
        let serving = self.token_server(buffer_id);
        let handed_over = self
            .tokens
            .get(&buffer_id)
            .is_some_and(|state| serving.as_ref().is_none_or(|(server, _)| *server != state.owner));
        if handed_over
            && let Some(old) = self.tokens.remove(&buffer_id)
            && let Some(asked) = old.in_flight
        {
            self.servers.cancel(&old.owner, asked);
        }
        let Some((server, offer)) = serving else {
            buffer_arc.write().marks.get_mut::<Tokens>().clear();
            return;
        };
        let Some(text_document) = self.tracked.get(&buffer_id).map(|tracked| tracked.document())
        else {
            return;
        };
        let (rope, asked_at) = {
            let buffer = buffer_arc.read();
            (buffer.rope.clone(), buffer.history.mutation_epoch())
        };
        let state = self.tokens.entry(buffer_id).or_insert_with(|| TokenState::new(server.clone()));
        if let Some(asked) = state.in_flight.take() {
            self.servers.cancel(&server, asked);
        }
        let id = self.servers.next_request_id();
        let previous = state.previous.as_ref().filter(|_| offer.delta);
        let base = previous.map(|previous| Arc::clone(&previous.data));
        let legend = Arc::clone(&offer.legend);
        let dispatch = dispatch.clone();
        let answered_by = server.clone();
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
        match previous {
            Some(previous) => {
                let params = SemanticTokensDeltaParams {
                    text_document,
                    previous_result_id: previous.result_id.clone(),
                    work_done_progress_params,
                    partial_result_params,
                };
                self.servers.request::<SemanticTokensDeltaRequest>(&server, id, &params, reply);
            }
            None => {
                let params = SemanticTokensParams {
                    text_document,
                    work_done_progress_params,
                    partial_result_params,
                };
                self.servers.request::<SemanticTokensRequest>(&server, id, &params, reply);
            }
        }
        state.in_flight = Some(id);
    }

    pub(crate) fn on_tokens_resolved(
        &mut self,
        resolved: &ResolvedTokens,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.take_tokens(resolved, ctx.buffers());
        if !self.stale_tokens.is_empty() {
            self.settling.arm(ctx.dispatch());
        }
        Ok(())
    }

    /// Holds on to an answer and, if it describes the text as it is, draws it.
    fn take_tokens(&mut self, resolved: &ResolvedTokens, buffers: &BufferStore) {
        let Some(state) = self.tokens.get_mut(&resolved.buffer_id) else {
            return;
        };
        if state.owner != resolved.server || state.in_flight != Some(resolved.id) {
            return;
        }
        state.in_flight = None;
        let Some(buffer_arc) = buffers.get(resolved.buffer_id) else {
            return;
        };
        let current = buffer_arc.read().history.mutation_epoch() == resolved.asked_at;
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
                let anchored =
                    tokens.iter().map(|token| (token.range, Tokens::defaults(), token.scope));
                buffer_arc.write().marks.get_mut::<Tokens>().replace_all_with(anchored);
            }
            Outcome::Unfit => {
                state.previous = None;
                self.stale_tokens.insert(resolved.buffer_id);
            }
            Outcome::Failed { retry } => {
                // Once per version, so a server that always refuses cannot keep it asking.
                if *retry
                    && current
                    && state.retried_at.replace(resolved.asked_at) != Some(resolved.asked_at)
                {
                    self.stale_tokens.insert(resolved.buffer_id);
                }
            }
        }
    }

    /// Hands every buffer `server` coloured to whichever server is next in line, drawing its
    /// tokens until then.
    pub(crate) fn drop_tokens_of(&mut self, server: &ServerKey) {
        let drawn: Vec<BufferId> = self
            .tokens
            .iter()
            .filter(|(_, state)| state.owner == *server)
            .map(|(buffer_id, _)| *buffer_id)
            .collect();
        for buffer_id in drawn {
            if let Some(asked) = self.tokens.remove(&buffer_id).and_then(|state| state.in_flight) {
                self.servers.cancel(server, asked);
            }
            self.stale_tokens.insert(buffer_id);
        }
    }

    /// Forgets a closed buffer's tokens; its marks went with it.
    pub(crate) fn forget_tokens(&mut self, buffer_id: BufferId) {
        if let Some(state) = self.tokens.remove(&buffer_id)
            && let Some(asked) = state.in_flight
        {
            self.servers.cancel(&state.owner, asked);
        }
    }

    /// Marks every buffer `server` colours to be asked again.
    fn mark_stale_by(&mut self, server: &ServerKey) {
        let coloured = self
            .tokens
            .iter()
            .filter(|(_, state)| state.owner == *server)
            .map(|(buffer_id, _)| *buffer_id);
        self.stale_tokens.extend(coloured);
    }

    pub(crate) fn on_tokens_stale(
        &mut self,
        stale: &StaleTokens,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.mark_stale_by(&stale.server);
        self.settling.arm(ctx.dispatch());
        Ok(())
    }
}

/// Draws each buffer's tokens into its syntax highlighting.
pub struct TokenDecoration;

impl DecorationProvider for TokenDecoration {
    fn enabled(&self, cx: &DecorationContext) -> bool {
        cx.marks.get::<Tokens>().is_some_and(|tree| !tree.is_empty())
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        let Some(tree) = cx.marks.get::<Tokens>() else {
            return;
        };
        let last_line = cx.text.len_lines().saturating_sub(1);
        let start = cx.text.line_to_char(cx.visible_doc_lines.start.min(last_line));
        let end = match cx.visible_doc_lines.end {
            line if line < cx.text.len_lines() => cx.text.line_to_char(line),
            _ => cx.text.len_chars(),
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
    use keydo_core::syntax::Loader;
    use keydo_core::transaction::Transaction;
    use ropey::Rope;
    use serde_json::json;

    use super::*;
    use crate::servers::RequestFailed;
    use crate::tests::key;
    use crate::tests::track;
    use crate::wire::capabilities::Capabilities;

    fn legend(types: &[&str], modifiers: &[&str]) -> Legend {
        Legend::read(&SemanticTokensLegend {
            token_types: types.iter().map(|name| (*name).to_string()).collect(),
            token_modifiers: modifiers.iter().map(|name| (*name).to_string()).collect(),
        })
    }

    /// `(text, scope)` for each token decoded from `data` against `text`.
    fn decoded(text: &str, data: &[u32], legend: &Legend) -> Vec<(String, &'static str)> {
        let rope = Rope::from_str(text);
        decode(data, legend, rope.slice(..))
            .into_iter()
            .map(|token| {
                (rope.slice(token.range.start..token.range.end).to_string(), token.scope.id.name())
            })
            .collect()
    }

    fn scope_name(legend: &Legend, token_type: u32, modifiers: u32) -> Option<&'static str> {
        legend.scope(token_type, modifiers).map(|scope| scope.id.name())
    }

    #[test]
    fn a_legend_draws_the_types_it_knows_and_leaves_the_rest_to_the_grammar() {
        let legend = legend(&["keyword", "comment", "leanSorryLike"], &[]);

        assert_eq!(scope_name(&legend, 0, 0), Some("keyword"));
        assert_eq!(scope_name(&legend, 1, 0), None, "comments are tree-sitter's");
        assert_eq!(scope_name(&legend, 2, 0), Some("keyword.control.exception"));
        assert_eq!(scope_name(&legend, 3, 0), None, "a type past the legend");
    }

    #[test]
    fn a_broad_type_refines_the_grammar_and_a_definite_one_replaces_it() {
        let legend = legend(&["keyword", "struct"], &[]);

        assert_eq!(legend.scope(0, 0).map(|scope| scope.merge), Some(ScopeMerge::Refine));
        assert_eq!(legend.scope(1, 0).map(|scope| scope.merge), Some(ScopeMerge::Replace));
    }

    #[test]
    fn a_control_flow_keyword_is_drawn_as_control_flow() {
        let legend = legend(&["keyword", "function"], &["async", CONTROL_FLOW]);

        assert_eq!(scope_name(&legend, 0, 0b10), Some("keyword.control"));
        assert_eq!(scope_name(&legend, 0, 0b01), Some("keyword"));
        assert_eq!(scope_name(&legend, 1, 0b10), Some("function"), "only keywords take it");
    }

    #[test]
    fn a_token_inside_other_text_is_left_to_the_grammar() {
        let legend = legend(&["function"], &[CONTROL_FLOW, INJECTED]);

        assert_eq!(scope_name(&legend, 0, 0b10), None);
        assert_eq!(scope_name(&legend, 0, 0b01), Some("function"));
    }

    #[test]
    fn tokens_are_read_relative_to_the_one_before() {
        let legend = legend(&["keyword", "variable"], &[]);
        let text = "def x := y\n  for i in z\n";
        let data = [0, 0, 3, 0, 0, 0, 4, 1, 1, 0, 1, 2, 3, 0, 0, 0, 4, 1, 1, 0];

        assert_eq!(
            decoded(text, &data, &legend),
            [
                ("def".to_string(), "keyword"),
                ("x".to_string(), "variable"),
                ("for".to_string(), "keyword"),
                ("i".to_string(), "variable"),
            ]
        );
    }

    #[test]
    fn columns_are_utf16_so_a_name_after_an_astral_char_lands_on_it() {
        let legend = legend(&["variable"], &[]);
        // `𝔸` is two UTF-16 units and one char; `α` is one of each.
        let text = "𝔸 α := β\n";
        let data = [0, 3, 1, 0, 0, 0, 5, 1, 0, 0];

        assert_eq!(
            decoded(text, &data, &legend),
            [("α".to_string(), "variable"), ("β".to_string(), "variable")]
        );
    }

    #[test]
    fn a_token_the_grammar_keeps_still_moves_the_ones_after_it() {
        let legend = legend(&["comment", "variable"], &[]);
        let text = "-- c\nx\n";
        let data = [0, 0, 4, 0, 0, 1, 0, 1, 1, 0];

        assert_eq!(decoded(text, &data, &legend), [("x".to_string(), "variable")]);
    }

    #[test]
    fn a_token_off_the_end_of_its_line_or_the_file_is_left_out() {
        let legend = legend(&["variable"], &[]);
        let text = "ab\ncd\n";
        let data = [0, 1, 5, 0, 0, 1, 0, 2, 0, 0, 9, 0, 1, 0, 0];

        assert_eq!(decoded(text, &data, &legend), [("cd".to_string(), "variable")]);
    }

    fn edit(start: u32, delete_count: u32, data: &[u32]) -> Edit {
        Edit { start, delete_count, data: data.to_vec() }
    }

    #[test]
    fn edits_apply_in_any_order_against_the_answer_they_edit() {
        let previous = [1, 2, 3, 4, 5, 6];
        let edits = vec![edit(4, 1, &[50, 51]), edit(0, 2, &[])];

        assert_eq!(apply_edits(&previous, edits), Some(vec![3, 4, 50, 51, 6]));
    }

    #[test]
    fn edits_that_overlap_or_run_past_the_answer_do_not_apply() {
        let previous = [1, 2, 3, 4];

        assert_eq!(apply_edits(&previous, vec![edit(3, 2, &[])]), None);
        assert_eq!(apply_edits(&previous, vec![edit(0, 2, &[]), edit(1, 1, &[])]), None);
        assert_eq!(apply_edits(&previous, vec![edit(4, 0, &[9])]), Some(vec![1, 2, 3, 4, 9]));
    }

    fn outcome(answer: Answer, previous: Option<&[u32]>) -> Outcome {
        let rope = Rope::from_str("x y\n");
        outcome_of(answer, previous, &legend(&["variable"], &[]), rope.slice(..))
    }

    #[test]
    fn a_delta_answer_is_read_as_edits_and_a_full_one_as_tokens() {
        let previous = [0, 0, 1, 0, 0];
        let delta = json!({ "resultId": "2", "edits": [{ "start": 5, "deleteCount": 0, "data": [0, 2, 1, 0, 0] }] });
        let Outcome::Tokens { result_id, data, tokens } = outcome(Ok(delta), Some(&previous))
        else {
            panic!("the edits fit");
        };
        assert_eq!(result_id.as_deref(), Some("2"));
        assert_eq!(*data, vec![0, 0, 1, 0, 0, 0, 2, 1, 0, 0]);
        assert_eq!(tokens.len(), 2);

        let full = json!({ "data": [0, 2, 1, 0, 0] });
        let Outcome::Tokens { result_id, tokens, .. } = outcome(Ok(full), Some(&previous)) else {
            panic!("a full answer to a delta question is still an answer");
        };
        assert_eq!(result_id, None);
        assert_eq!(tokens.len(), 1);
    }

    #[test]
    fn edits_with_nothing_to_edit_are_unfit() {
        let delta = json!({ "edits": [] });
        assert!(matches!(outcome(Ok(delta), None), Outcome::Unfit));
    }

    #[test]
    fn a_failure_is_worth_retrying_only_when_the_protocol_says_so() {
        let modified = RequestFailed::Server {
            method: "textDocument/semanticTokens/full",
            code: -32801,
            message: String::new(),
        };
        assert!(matches!(outcome(Err(modified), None), Outcome::Failed { retry: true }));
        let gone = RequestFailed::Disconnected { method: "textDocument/semanticTokens/full" };
        assert!(matches!(outcome(Err(gone), None), Outcome::Failed { retry: false }));
    }

    /// A plugin tracking one buffer against `servers`, all of which offer tokens.
    struct Fixture {
        plugin: LspPlugin,
        buffers: Arc<BufferStore>,
        buffer_id: BufferId,
    }

    fn offer(delta: bool) -> Offer {
        Offer { legend: Arc::new(legend(&["variable", "keyword"], &[])), delta }
    }

    fn fixture(text: &str, servers: &[ServerKey]) -> Fixture {
        let buffers = Arc::new(BufferStore::new());
        let buffer =
            Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer");
        let buffer_id = buffer.id;
        buffers.insert(buffer);
        let mut plugin = LspPlugin::default();
        track(&mut plugin, buffer_id, "/work/a.lean", servers.to_vec());
        for server in servers {
            let caps =
                Capabilities { semantic_tokens: Some(offer(true)), ..Capabilities::default() };
            plugin.capabilities.insert(server.clone(), caps);
        }
        Fixture { plugin, buffers, buffer_id }
    }

    impl Fixture {
        fn epoch(&self) -> u64 {
            self.buffers.get(self.buffer_id).expect("open").read().history.mutation_epoch()
        }

        /// `server`'s answer to request `id`, asked at `asked_at`: tokens over these char ranges.
        fn answer(&mut self, server: &ServerKey, id: i64, asked_at: u64, outcome: Outcome) {
            let state = self
                .plugin
                .tokens
                .entry(self.buffer_id)
                .or_insert_with(|| TokenState::new(server.clone()));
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
                data: Arc::new(vec![result_id.len() as u32]),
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
                Transaction::change(&guard.rope, [(from, to, Some(text.into()))].into_iter())
                    .changes()
                    .clone();
            let base = guard.history.mutation_epoch();
            guard.apply(&changes, base, &Loader::default()).expect("applies");
        }

        /// The text each shown token covers, in document order.
        fn shown(&self) -> Vec<String> {
            let buffer = self.buffers.get(self.buffer_id).expect("open");
            let guard = buffer.read();
            let Some(tree) = guard.marks.get::<Tokens>() else { return Vec::new() };
            let everywhere = Range { start: 0, end: guard.rope.len_chars() + 1 };
            let mut shown: Vec<(usize, String)> = tree
                .overlapping_with(everywhere)
                .filter(|(mark, _)| mark.is_valid())
                .map(|(mark, _)| {
                    (
                        mark.range.start,
                        guard.rope.slice(mark.range.start..mark.range.end).to_string(),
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
        let state = &fixture.plugin.tokens[&fixture.buffer_id];
        assert_eq!(state.previous.as_ref().map(|previous| previous.result_id.as_str()), Some("22"));
    }

    #[test]
    fn an_answer_to_a_superseded_question_is_dropped() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let first = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, first);

        fixture.plugin.tokens.get_mut(&fixture.buffer_id).expect("owned").in_flight = Some(3);
        let superseded = ResolvedTokens {
            buffer_id: fixture.buffer_id,
            server: server.clone(),
            id: 2,
            asked_at: epoch,
            outcome: fixture.tokens("2", &[(4, 7)]),
        };
        fixture.plugin.take_tokens(&superseded, &fixture.buffers);

        assert_eq!(fixture.shown(), ["foo"]);
        assert_eq!(fixture.plugin.tokens[&fixture.buffer_id].in_flight, Some(3));
    }

    #[test]
    fn a_refusal_worth_retrying_asks_again_once_per_version() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();

        fixture.answer(&server, 1, epoch, Outcome::Failed { retry: true });
        assert!(fixture.plugin.stale_tokens.contains(&fixture.buffer_id));

        fixture.plugin.stale_tokens.clear();
        fixture.answer(&server, 2, epoch, Outcome::Failed { retry: true });
        assert!(fixture.plugin.stale_tokens.is_empty(), "not twice for the same text");

        fixture.answer(&server, 3, epoch, Outcome::Failed { retry: false });
        assert!(fixture.plugin.stale_tokens.is_empty());
    }

    #[test]
    fn unfit_edits_forget_the_base_and_ask_again() {
        let server = key("rust-analyzer");
        let mut fixture = fixture("foo\n", std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        let first = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&server, 1, epoch, first);

        fixture.answer(&server, 2, epoch, Outcome::Unfit);

        assert!(fixture.plugin.tokens[&fixture.buffer_id].previous.is_none());
        assert!(fixture.plugin.stale_tokens.contains(&fixture.buffer_id));
        assert_eq!(fixture.shown(), ["foo"], "what is drawn stays until a full answer");
    }

    fn owner(fixture: &Fixture) -> Option<&ServerKey> {
        fixture.plugin.tokens.get(&fixture.buffer_id).map(TokenState::owner)
    }

    #[test]
    fn the_first_server_in_order_draws_and_takes_over_when_it_arrives() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo bar\n", &[first.clone(), second.clone()]);
        fixture.plugin.capabilities.remove(&first);
        let (buffers, dispatch) = (Arc::clone(&fixture.buffers), crate::tests::silent());

        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        assert_eq!(owner(&fixture), Some(&second));
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        fixture.answer(&second, 1, epoch, drawn);
        assert_eq!(fixture.shown(), ["foo"]);

        let caps = Capabilities { semantic_tokens: Some(offer(false)), ..Capabilities::default() };
        fixture.plugin.capabilities.insert(first.clone(), caps);
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);

        assert_eq!(owner(&fixture), Some(&first));
        assert!(fixture.plugin.tokens[&fixture.buffer_id].previous.is_none());
        assert_eq!(fixture.shown(), ["foo"], "drawn until the new server answers");
        let id = fixture.plugin.tokens[&fixture.buffer_id].in_flight.expect("asked");
        let taken_over = fixture.tokens("2", &[(4, 7)]);
        fixture.answer(&first, id, epoch, taken_over);
        assert_eq!(fixture.shown(), ["bar"]);
    }

    #[test]
    fn a_server_that_stops_hands_its_buffers_on() {
        let (first, second) = (key("lean"), key("other"));
        let mut fixture = fixture("foo bar\n", &[first.clone(), second.clone()]);
        let (buffers, dispatch) = (Arc::clone(&fixture.buffers), crate::tests::silent());
        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        let epoch = fixture.epoch();
        let drawn = fixture.tokens("1", &[(0, 3)]);
        let id = fixture.plugin.tokens[&fixture.buffer_id].in_flight.expect("asked");
        fixture.answer(&first, id, epoch, drawn);

        fixture.plugin.drop_tokens_of(&first);
        fixture.plugin.forget(&first);
        assert_eq!(fixture.shown(), ["foo"]);
        assert!(fixture.plugin.stale_tokens.contains(&fixture.buffer_id));

        fixture.plugin.pull_tokens(fixture.buffer_id, &buffers, &dispatch);
        assert_eq!(owner(&fixture), Some(&second));
    }

    #[test]
    fn with_no_server_left_the_tokens_are_cleared() {
        let server = key("lean");
        let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
        let (buffers, dispatch) = (Arc::clone(&fixture.buffers), crate::tests::silent());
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
        assert!(fixture.plugin.stale_tokens.is_empty());
        fixture.plugin.mark_stale_by(&first);
        assert!(fixture.plugin.stale_tokens.contains(&fixture.buffer_id));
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
