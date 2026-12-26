use keydo_core::action::Switch;
use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::config::GlobalConfig;
use keydo_core::extensions::Extensions;
use keydo_core::mark::store::MarkStore;
use keydo_core::settings::SettingChange;
use keydo_core::syntax::LanguageRegistry;
use keydo_core::test::engine;
use keydo_core::test::engine::providing;
use keydo_core::transaction::Transaction;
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
        let describes = Neighbour::Before;
        let anchored = Anchored { text: (*hint).into(), describes, server: server.clone() };
        tree.insert(describes.range(rope.slice(..), *at), anchored);
    }
    inline_text(&rope, &marks)
}

fn inline_text(rope: &Rope, marks: &MarkStore) -> Vec<(usize, String)> {
    let extensions = Extensions::default();
    let doc = DocumentView::for_test(rope.slice(..), marks, &extensions, 0, WINDOW);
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
    let anchored = Anchored {
        text: ": i32".into(),
        describes: Neighbour::Before,
        server: key("rust-analyzer"),
    };
    marks.get_mut::<Hints>().insert(Range { start: 4, end: 9 }, anchored);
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
                    describes: Neighbour::Before,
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
            .map(|(mark, hint)| (hint.drawn_at(mark.range), hint.text.to_string()))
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
fn an_answers_hints_are_drawn_until_the_text_they_describe_is_deleted() {
    let server = key("rust-analyzer");
    let mut fixture = fixture(std::slice::from_ref(&server));
    let hint = |character, describes| Hint {
        position: Position { line: 0, character },
        text: "hint".into(),
        describes,
    };
    fixture.asking(&server, 1);
    let resolved = ResolvedHints {
        buffer_id: fixture.buffer_id,
        server,
        id: 1,
        asked_at: fixture.epoch(),
        hints: Some(vec![hint(9, Neighbour::Before), hint(14, Neighbour::After)]),
    };
    fixture.plugin.anchor_hints(&resolved, &fixture.buffers).expect("handled");
    let buffer = fixture.buffers.get(fixture.buffer_id).expect("open");
    let mut buffer = buffer.write();

    let mut drawn = inline_text(buffer.rope(), buffer.marks());
    drawn.sort();
    assert_eq!(drawn, [(9, "hint".to_string()), (14, "hint".to_string())]);

    let delete = [(4, 9, None), (14, 15, None)];
    let delete = Transaction::change(buffer.rope(), delete.into_iter());
    let epoch = buffer.history().mutation_epoch();
    buffer.apply(delete.changes(), epoch, &LanguageRegistry::default()).expect("applied");
    assert!(inline_text(buffer.rope(), buffer.marks()).is_empty());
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

/// Where a hint at `at` in `text` is drawn once `from..to` is replaced with `insert`.
fn drawn_after(
    text: &str,
    (at, describes): (usize, Neighbour),
    (from, to, insert): (usize, usize, &str),
) -> Option<usize> {
    let rope = Rope::from_str(text);
    let mut buffer = Buffer::builder().from_rope("test", rope.clone()).build().expect("buffer");
    let id = buffer.marks_mut().get_mut::<Hints>().insert_with(
        describes.range(rope.slice(..), at),
        describes.mark_options(),
        Anchored { text: "hint".into(), describes, server: key("rust-analyzer") },
    );
    let edit = (from, to, (!insert.is_empty()).then(|| insert.into()));
    let edit = Transaction::change(&rope, [edit].into_iter());
    let epoch = buffer.history().mutation_epoch();
    buffer.apply(edit.changes(), epoch, &LanguageRegistry::default()).expect("applied");

    let tree = buffer.marks().get::<Hints>().expect("hints");
    let hint = tree.payload(id).expect("hidden, not removed, so that undo brings it back");
    tree.get(id).map(|mark| hint.drawn_at(mark.range))
}

#[test]
fn a_hint_goes_with_the_text_it_describes() {
    let text = "a;\nlet foo = f(bar);\nb;\n";
    let (foo, bar) = ((10, Neighbour::Before), (15, Neighbour::After));

    for hint in [foo, bar] {
        assert_eq!(drawn_after(text, hint, (3, 21, "")), None, "its line deleted");
        assert_eq!(drawn_after(text, hint, (2, 21, "")), None, "and the line break before");
        assert_eq!(drawn_after(text, hint, (0, 24, "c;\nd;\n")), None, "replaced");
    }
    assert_eq!(drawn_after(text, foo, (7, 10, "")), None, "just the name");
    assert_eq!(drawn_after(text, bar, (15, 18, "")), None, "just the argument");
    assert_eq!(drawn_after(text, bar, (4, 18, "x + y")), None, "replaced up to its end");
    for text in ["f(\"\", b)", "f(\"\",b)", "f(\"\").len()"] {
        assert_eq!(drawn_after(text, (2, Neighbour::After), (2, 4, "")), None, "{text}");
    }
    assert_eq!(drawn_after("f()\n", (3, Neighbour::Before), (2, 3, "")), None, "no word");
}

#[test]
fn a_hint_stays_with_what_is_left_of_the_text_it_describes() {
    let text = "let foo = f(bar);\n";
    let (foo, bar) = ((7, Neighbour::Before), (12, Neighbour::After));

    assert_eq!(drawn_after(text, foo, (6, 7, "")), Some(6));
    assert_eq!(drawn_after(text, foo, (7, 7, "d")), Some(8), "more of the name");
    assert_eq!(drawn_after(text, foo, (7, 7, "\n")), Some(7), "not the next line");
    assert_eq!(drawn_after(text, foo, (4, 4, "mut ")), Some(11));
    assert_eq!(drawn_after(text, bar, (12, 13, "")), Some(12));
    assert_eq!(drawn_after(text, bar, (12, 12, "&")), Some(12));
    assert_eq!(drawn_after(text, bar, (0, 0, "\n")), Some(13));
    assert_eq!(drawn_after("f(&bar)", (2, Neighbour::After), (3, 6, "")), Some(2));
}

#[test]
fn a_hint_with_no_text_on_its_side_is_a_point() {
    let rope = Rope::from_str("a");

    let before = Neighbour::Before.range(rope.slice(..), 0);
    let after = Neighbour::After.range(rope.slice(..), 1);

    assert_eq!((before.start, before.end), (0, 0));
    assert_eq!((after.start, after.end), (1, 1));
}

#[test]
fn a_parameter_hint_describes_the_argument_after_it() {
    let result = json!([
        { "position": at(0, 4), "label": ": i32", "kind": 1 },
        { "position": at(0, 9), "label": "count:", "kind": 2 },
        { "position": at(0, 9), "label": "count:", "paddingRight": true },
    ]);

    let hints = from_wire(result).expect("a list");

    assert_eq!(hints[0].describes, Neighbour::Before, "a type describes the name before it");
    assert_eq!(hints[1].describes, Neighbour::After);
    assert_eq!(hints[2].describes, Neighbour::After, "padded only on the right reads as one");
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
