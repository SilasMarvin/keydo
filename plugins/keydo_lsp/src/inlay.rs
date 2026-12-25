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
mod tests {

    use keydo_core::action::Switch;
    use keydo_core::buffer::core::Buffer;
    use keydo_core::config::EditorConfig;
    use keydo_core::config::GlobalConfig;
    use keydo_core::extensions::Extensions;
    use keydo_core::mark::store::MarkStore;
    use keydo_core::settings::SettingChange;
    use keydo_core::test::engine;
    use keydo_core::test::engine::providing;
    use keydo_core::tui::widget::document::formatter::TextFormat;
    use keydo_types::WindowId;
    use ropey::Rope;
    use serde_json::json;

    use super::*;
    use crate::Held;
    use crate::servers::Outbound;
    use crate::settings::ToggleInlayHints;
    use crate::tests::key;
    use crate::tests::sent;
    use crate::tests::silent;
    use crate::tests::track;
    use crate::wire::capabilities::Capabilities;

    const WINDOW: WindowId = WindowId::new(1);

    /// The inline text `InlayLayout` puts into `text`, given hints at these offsets.
    fn laid_out(text: &str, hints: &[(usize, &str)]) -> Vec<(usize, String)> {
        let rope = Rope::from_str(text);
        let mut marks = MarkStore::new();
        let server = ServerKey { name: "rust-analyzer".into(), root: "/w".into() };
        let tree = marks.get_mut::<Hints>();
        for (at, hint) in hints {
            let anchored = Anchored { text: (*hint).into(), server: server.clone() };
            tree.insert(Range { start: *at, end: *at }, anchored);
        }
        let extensions = Extensions::default();
        let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, 0, WINDOW);
        let mut sink = LayoutSink::default();
        providing(EditorConfig::default(), |ctx| {
            InlayLayout.layout(ctx, doc, &TextFormat::default(), &mut sink);
        });
        sink.emitted_inline_text().map(|(at, text)| (at, text.to_string())).collect()
    }

    #[test]
    fn hints_are_laid_out_only_while_switched_on() {
        let rope = Rope::from_str("let total = 1;\n");
        let mut marks = MarkStore::new();
        let anchored = Anchored { text: ": i32".into(), server: key("rust-analyzer") };
        marks.get_mut::<Hints>().insert(Range { start: 9, end: 9 }, anchored);
        let extensions = Extensions::default();
        let enabled = |config: &GlobalConfig| {
            let doc = DocumentView::for_test(rope.slice(..), &marks, &extensions, 0, WINDOW);
            providing(config.editor.clone(), |ctx| InlayLayout.enabled(ctx, doc))
        };
        let env = engine::env(EditorConfig::default());
        let mut config = GlobalConfig::clone(&env.live_config().load().config);
        let toggle = SettingChange::new::<ToggleInlayHints>(Switch::Toggle);

        assert!(enabled(&config), "on by default");
        assert!(toggle.apply(&mut config));
        assert!(!enabled(&config));
        assert!(toggle.apply(&mut config));
        assert!(enabled(&config));
    }

    #[test]
    fn each_hint_is_laid_out_where_its_mark_sits() {
        let mut laid = laid_out("let total = f(1);\n", &[(9, ": i32"), (14, "x: ")]);
        laid.sort();

        assert_eq!(laid, [(9, ": i32".to_string()), (14, "x: ".to_string())]);
    }

    fn at(line: usize, character: usize) -> Value {
        json!({ "line": line, "character": character })
    }

    /// A plugin tracking one buffer against `servers`, all of which offer hints.
    struct Fixture {
        plugin: LspPlugin,
        buffers: BufferReads,
        buffer_id: BufferId,
    }

    fn fixture(servers: &[ServerKey]) -> Fixture {
        let buffer = Buffer::builder()
            .from_rope("test", Rope::from_str("let total = f(1);\n"))
            .build()
            .expect("buffer");
        let buffer_id = buffer.id();
        let buffers = crate::tests::reads_holding(buffer);
        let mut plugin = LspPlugin::default();
        track(&mut plugin, buffer_id, "/work/a.rs", servers.to_vec());
        let held = Held { text: Rope::from_str("let total = f(1);\n"), version: 0 };
        plugin.sent.insert("/work/a.rs".into(), held);
        for server in servers {
            let caps = Capabilities { inlay_hint: true, ..Capabilities::default() };
            plugin.capabilities.insert(server.clone(), caps);
        }
        Fixture { plugin, buffers, buffer_id }
    }

    impl Fixture {
        fn epoch(&self) -> u64 {
            self.buffers.get(self.buffer_id).expect("open").read().history().mutation_epoch()
        }

        fn asking(&mut self, server: &ServerKey, id: i64) {
            self.plugin.in_flight_hints.insert((server.clone(), self.buffer_id), id);
        }

        /// `server`'s answer to request `id`: a hint at each column of the first line.
        fn answer(&mut self, server: &ServerKey, id: i64, asked_at: u64, at: Option<&[u32]>) {
            let hints = at.map(|columns| {
                columns
                    .iter()
                    .map(|column| Hint {
                        position: Position { line: 0, character: *column },
                        text: server.name.clone(),
                        stays_with: Assoc::After,
                    })
                    .collect()
            });
            let resolved = ResolvedHints {
                buffer_id: self.buffer_id,
                server: server.clone(),
                id,
                asked_at,
                hints,
            };
            self.plugin.anchor_hints(&resolved, &self.buffers).expect("handled");
        }

        /// The hints anchored now, as (offset, text), in document order.
        fn shown(&self) -> Vec<(usize, String)> {
            let buffer = self.buffers.get(self.buffer_id).expect("open");
            let guard = buffer.read();
            let Some(tree) = guard.marks().get::<Hints>() else { return Vec::new() };
            let everywhere = Range { start: 0, end: guard.rope().len_chars() + 1 };
            let mut shown: Vec<(usize, String)> = tree
                .overlapping_with(everywhere)
                .map(|(mark, hint)| (mark.range.start, hint.text.to_string()))
                .collect();
            shown.sort();
            shown
        }
    }

    #[test]
    fn hints_measured_against_text_the_buffer_has_passed_are_dropped() {
        let server = key("rust-analyzer");
        let mut fixture = fixture(std::slice::from_ref(&server));
        let epoch = fixture.epoch();

        fixture.asking(&server, 7);
        fixture.answer(&server, 7, epoch + 1, Some(&[9]));
        assert!(fixture.shown().is_empty(), "an answer about other text shows nothing");

        fixture.asking(&server, 8);
        fixture.answer(&server, 8, epoch, Some(&[9]));
        assert_eq!(fixture.shown(), [(9, "rust-analyzer".to_string())]);
    }

    #[test]
    fn an_answer_to_a_superseded_request_is_dropped() {
        let server = key("rust-analyzer");
        let mut fixture = fixture(std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        fixture.asking(&server, 8);

        fixture.answer(&server, 7, epoch, Some(&[9]));

        assert!(fixture.shown().is_empty());
        let slot = fixture.plugin.in_flight_hints.get(&(server, fixture.buffer_id));
        assert_eq!(slot, Some(&8), "the newer request still counts as asked");
    }

    #[test]
    fn a_failed_answer_keeps_the_hints_and_an_empty_one_clears_them() {
        let server = key("rust-analyzer");
        let mut fixture = fixture(std::slice::from_ref(&server));
        let epoch = fixture.epoch();
        fixture.asking(&server, 1);
        fixture.answer(&server, 1, epoch, Some(&[9]));

        fixture.asking(&server, 2);
        fixture.answer(&server, 2, epoch, None);
        assert_eq!(fixture.shown().len(), 1, "no answer says nothing about the hints");

        fixture.asking(&server, 3);
        fixture.answer(&server, 3, epoch, Some(&[]));
        assert!(fixture.shown().is_empty(), "nothing to show is an answer");
    }

    #[test]
    fn one_servers_answer_replaces_only_its_own_hints() {
        let (first, second) = (key("rust-analyzer"), key("clippy"));
        let mut fixture = fixture(&[first.clone(), second.clone()]);
        let epoch = fixture.epoch();
        fixture.asking(&first, 1);
        fixture.asking(&second, 2);
        fixture.answer(&first, 1, epoch, Some(&[4]));
        fixture.answer(&second, 2, epoch, Some(&[9]));

        fixture.asking(&first, 3);
        fixture.answer(&first, 3, epoch, Some(&[14]));

        assert_eq!(fixture.shown(), [(9, "clippy".to_string()), (14, "rust-analyzer".to_string())]);
    }

    #[test]
    fn a_server_that_stops_takes_its_hints_with_it() {
        let (first, second) = (key("rust-analyzer"), key("clippy"));
        let mut fixture = fixture(&[first.clone(), second.clone()]);
        let epoch = fixture.epoch();
        fixture.asking(&first, 1);
        fixture.asking(&second, 2);
        fixture.answer(&first, 1, epoch, Some(&[4]));
        fixture.answer(&second, 2, epoch, Some(&[9]));

        fixture.plugin.drop_hints_of(&first, &fixture.buffers);
        fixture.plugin.forget(&first);

        assert_eq!(fixture.shown(), [(9, "clippy".to_string())]);
        assert!(!fixture.plugin.in_flight_hints.keys().any(|(server, _)| *server == first));
    }

    #[test]
    fn asking_again_cancels_the_last_question_and_skips_servers_without_hints() {
        let (hinting, silent_server) = (key("rust-analyzer"), key("taplo"));
        let mut fixture = fixture(&[hinting.clone(), silent_server.clone()]);
        fixture.plugin.capabilities.insert(silent_server.clone(), Capabilities::default());
        let mut to_hinting = fixture.plugin.servers.connect(hinting.clone());
        let mut to_silent = fixture.plugin.servers.connect(silent_server);

        let bus = silent();
        fixture.plugin.pull_hints(fixture.buffer_id, &fixture.buffers, &bus);
        fixture.plugin.pull_hints(fixture.buffer_id, &fixture.buffers, &bus);

        let (mut asked, mut cancelled) = (Vec::new(), Vec::new());
        for outbound in sent(&mut to_hinting) {
            match outbound {
                Outbound::Request { id, method, .. } => {
                    assert_eq!(method, "textDocument/inlayHint");
                    asked.push(id);
                }
                Outbound::Cancel { id } => cancelled.push(id),
                _ => {}
            }
        }
        assert_eq!(asked.len(), 2);
        assert_eq!(cancelled, [asked[0]], "the first question is withdrawn by the second");
        assert!(sent(&mut to_silent).is_empty(), "a server without hints is not asked");
    }

    #[test]
    fn hints_are_not_asked_for_text_the_servers_have_not_been_told_of() {
        let server = key("rust-analyzer");
        let mut fixture = fixture(std::slice::from_ref(&server));
        let mut to_server = fixture.plugin.servers.connect(server);
        let behind = Held { text: Rope::from_str("let tota = f(1);\n"), version: 0 };
        fixture.plugin.sent.insert("/work/a.rs".into(), behind);

        fixture.plugin.pull_hints(fixture.buffer_id, &fixture.buffers, &silent());

        assert!(sent(&mut to_server).is_empty(), "nothing asked");
        assert!(fixture.plugin.stale_hints.contains(&fixture.buffer_id), "asked once told");
    }

    #[test]
    fn a_parameter_hint_stays_with_the_argument_after_it() {
        let result = json!([
            { "position": at(0, 4), "label": ": i32", "kind": 1 },
            { "position": at(0, 9), "label": "count:", "kind": 2 },
            { "position": at(0, 9), "label": "count:", "paddingRight": true },
        ]);

        let hints = from_wire(result).expect("a list");

        assert_eq!(hints[0].stays_with, Assoc::After, "a type goes with the name before it");
        assert_eq!(hints[1].stays_with, Assoc::Before);
        assert_eq!(hints[2].stays_with, Assoc::Before, "padded only on the right reads as one");
    }

    #[test]
    fn a_plain_label_is_read_with_the_padding_the_server_asked_for() {
        let result = json!([
            { "position": at(3, 9), "label": ": i32", "kind": 1 },
            { "position": at(4, 2), "label": "count:", "kind": 2, "paddingRight": true },
        ]);

        let hints = from_wire(result).expect("a list");

        assert_eq!(hints.len(), 2);
        assert_eq!(hints[0].text, ": i32");
        assert_eq!(hints[0].position.line, 3);
        assert_eq!(hints[1].text, "count: ", "a trailing space, because it was asked for");
    }

    #[test]
    fn a_label_in_parts_is_joined_into_what_it_reads_as() {
        let result = json!([{
            "position": at(1, 1),
            "label": [
                { "value": ": " },
                {
                    "value": "Vec",
                    "location": {
                        "uri": "file:///v.rs",
                        "range": { "start": at(4, 11), "end": at(4, 14) },
                    },
                },
                { "value": "<i32>" },
            ],
        }]);

        assert_eq!(from_wire(result).expect("a list")[0].text, ": Vec<i32>");
    }

    #[test]
    fn padding_on_both_sides_is_kept_on_both_sides() {
        let result = json!([{
            "position": at(0, 0),
            "label": "x",
            "paddingLeft": true,
            "paddingRight": true,
        }]);

        assert_eq!(from_wire(result).expect("a list")[0].text, " x ");
    }

    #[test]
    fn a_label_that_says_nothing_is_not_a_hint() {
        let result = json!([
            { "position": at(0, 0), "label": "   " },
            { "position": at(0, 1), "label": "" },
            { "position": at(0, 2), "label": [] },
        ]);

        assert!(from_wire(result).expect("a list").is_empty());
    }

    #[test]
    fn a_server_with_nothing_to_add_is_not_an_error() {
        assert!(from_wire(Value::Null).is_some_and(|hints| hints.is_empty()));
        assert!(from_wire(json!([])).is_some_and(|hints| hints.is_empty()));
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_not_read_as_no_hints() {
        assert!(from_wire(json!({ "position": at(0, 0), "label": ": i32" })).is_none());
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

        let hints = from_wire(result).expect("a list");

        assert_eq!(hints.len(), 2);
        assert_eq!(hints[1].text, ": bool");
    }
}
