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
    let buffer = Buffer::builder().from_rope("test", Rope::from_str(text)).build().expect("buffer");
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
            .map(|(mark, _)| {
                (mark.range.start, guard.rope().slice(mark.range.start..mark.range.end).to_string())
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
fn a_token_whose_text_is_replaced_waits_for_the_next_answer() {
    let server = key("rust-analyzer");
    let mut fixture = fixture("foo bar\n", std::slice::from_ref(&server));
    let epoch = fixture.epoch();
    let tokens = fixture.tokens("1", &[(0, 3), (4, 7)]);
    fixture.answer(&server, 1, epoch, tokens);

    fixture.type_over(0, 3, "qux");

    assert_eq!(fixture.shown(), ["bar"], "what `foo` was may not be what `qux` is");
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

    fixture.plugin.tokens.by_buffer.get_mut(&fixture.buffer_id).expect("owned").in_flight = Some(3);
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
