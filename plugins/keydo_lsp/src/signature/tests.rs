use keydo_core::buffer::events::BufferOpened;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::WindowOpened;
use serde_json::json;

use super::*;
use crate::servers::Notice;
use crate::servers::Outbound;
use crate::tests;
use crate::tests::sync::Serving;

const BUFFER: BufferId = BufferId::new(7);

fn answer(active: u64) -> Value {
    json!({
        "signatures": [{
            "label": "fn compute(first: i32, second: i32, label: &str) -> i32",
            "documentation": { "kind": "markdown", "value": "Adds things up." },
            "parameters": [
                { "label": [11, 21] },
                { "label": [23, 34] },
                { "label": [36, 47] },
            ],
            "activeParameter": active,
        }],
        "activeSignature": 0,
        "activeParameter": active,
    })
}

#[test]
fn the_argument_being_typed_is_the_one_marked() {
    let signature = from_wire(answer(1)).expect("a signature");

    assert!(signature.label.starts_with("fn compute("));
    let (start, end) = signature.active.expect("an active parameter");
    assert_eq!(&signature.label[start..end], "second: i32");
    assert_eq!(signature.documentation.as_deref(), Some("Adds things up."));
}

#[test]
fn moving_to_the_next_argument_moves_the_span() {
    let first = from_wire(answer(0)).expect("a signature");
    let third = from_wire(answer(2)).expect("a signature");

    let (start, end) = first.active.expect("a span");
    assert_eq!(&first.label[start..end], "first: i32");
    let (start, end) = third.active.expect("a span");
    assert_eq!(&third.label[start..end], "label: &str");
}

/// The signature's own `activeParameter` is the more specific of the two, which is what
/// lets two overloads number their parameters differently.
#[test]
fn a_signatures_own_active_parameter_beats_the_answers() {
    let result = json!({
        "signatures": [{
            "label": "f(a, b)",
            "parameters": [{ "label": [2, 3] }, { "label": [5, 6] }],
            "activeParameter": 1,
        }],
        "activeParameter": 0,
    });

    let signature = from_wire(result).expect("a signature");

    let (start, end) = signature.active.expect("a span");
    assert_eq!(&signature.label[start..end], "b");
}

#[test]
fn a_signature_saying_no_parameter_is_active_overrides_the_answer() {
    let result = json!({
        "signatures": [{
            "label": "f(a, b)",
            "parameters": [{ "label": [2, 3] }, { "label": [5, 6] }],
            "activeParameter": null,
        }],
        "activeParameter": 1,
    });

    assert_eq!(from_wire(result).expect("a signature").active, None);
}

#[test]
fn the_overload_the_server_chose_is_the_one_shown() {
    let result = json!({
        "signatures": [{ "label": "f(a)" }, { "label": "f(a, b)" }],
        "activeSignature": 1,
    });

    assert_eq!(from_wire(result).expect("a signature").label, "f(a, b)");
}

#[test]
fn a_parameter_the_label_does_not_contain_marks_nothing() {
    // Rather than marking from the start of the label, which is not where it is.
    let result = json!({
        "signatures": [{
            "label": "f(alpha)",
            "parameters": [{ "label": "beta" }],
        }],
        "activeParameter": 0,
    });

    assert_eq!(from_wire(result).expect("a signature").active, None);
}

#[test]
fn an_offset_landing_inside_a_character_marks_nothing() {
    // 🎉 is two UTF-16 units; an offset of 3 is the middle of it, so the server and the
    // label disagree about the label and there is no span to believe.
    let result = json!({
        "signatures": [{
            "label": "f(🎉)",
            "parameters": [{ "label": [3, 4] }],
        }],
        "activeParameter": 0,
    });

    assert_eq!(from_wire(result).expect("a signature").active, None);
}

#[test]
fn a_span_that_ends_before_it_starts_marks_nothing() {
    let result = json!({
        "signatures": [{
            "label": "f(alpha)",
            "parameters": [{ "label": [7, 2] }],
        }],
        "activeParameter": 0,
    });

    assert_eq!(from_wire(result).expect("a signature").active, None, "not a panic");
}

#[test]
fn a_trigger_character_is_recognised_only_at_the_end_of_what_was_typed() {
    let caps = Capabilities {
        signature_help: true,
        signature_triggers: vec!["(".to_string(), ",".to_string()],
        ..Capabilities::default()
    };

    assert!(starts_a_call(&caps, "max("), "an opening bracket starts a call");
    assert!(starts_a_call(&caps, "max(1,"), "so does a comma, for the next argument");
    assert!(!starts_a_call(&caps, "max(1)"), "a closing bracket does not");
    assert!(!starts_a_call(&caps, "see max(1, 2) above"), "nor a bracket in pasted prose");
}

#[test]
fn a_server_that_does_not_offer_signatures_is_not_asked_for_one() {
    let caps = Capabilities {
        signature_help: false,
        signature_triggers: vec!["(".to_string()],
        ..Capabilities::default()
    };

    assert!(!starts_a_call(&caps, "max("), "the trigger list is not an offer to answer");
}

#[test]
fn an_answer_stops_being_wanted_once_the_window_moves_on() {
    let insert = ModeId::new("test.insert");
    let normal = ModeId::new("test.normal");
    let asked_in = (BUFFER, insert);

    assert!(still_wanted(asked_in, Some(BUFFER), insert), "same buffer, same mode");
    assert!(!still_wanted(asked_in, Some(BUFFER), normal), "left the mode it was typed in");
    assert!(
        !still_wanted(asked_in, Some(BufferId::new(8)), insert),
        "the window shows another buffer"
    );
    assert!(!still_wanted(asked_in, None, insert), "the window shows no buffer at all");
}

#[test]
fn two_parameters_spelled_the_same_are_told_apart_by_order() {
    // clangd sends exactly this for `int max(int, int)` when the client cannot read
    // offsets: two labels that are the same text, told apart only by where they sit.
    let result = json!({
        "signatures": [{
            "label": "int max(int, int)",
            "parameters": [{ "label": "int" }, { "label": "int" }],
        }],
        "activeParameter": 1,
    });

    let signature = from_wire(result).expect("a signature");

    let (start, _) = signature.active.expect("a span");
    assert_eq!(start, 13, "the second int, not the first and not the return type");
}

#[test]
fn a_parameter_is_not_found_inside_an_earlier_one() {
    // typescript-language-server always sends text labels, and `a: string` appears in the
    // callback type before it appears as the parameter it names.
    let result = json!({
        "signatures": [{
            "label": "apply(fn: (a: string) => void, a: string)",
            "parameters": [{ "label": "fn: (a: string) => void" }, { "label": "a: string" }],
        }],
        "activeParameter": 1,
    });

    let signature = from_wire(result).expect("a signature");

    let (start, end) = signature.active.expect("a span");
    assert_eq!(start, 31, "the argument, not the one inside the callback type");
    assert_eq!(&signature.label[start..end], "a: string");
}

#[test]
fn a_parameter_that_names_itself_is_found_in_the_label() {
    let result = json!({
        "signatures": [{
            "label": "f(alpha, beta)",
            "parameters": [{ "label": "alpha" }, { "label": "beta" }],
        }],
        "activeParameter": 1,
    });

    let signature = from_wire(result).expect("a signature");

    let (start, end) = signature.active.expect("a span");
    assert_eq!(&signature.label[start..end], "beta");
}

/// Offsets are UTF-16, and a label can contain anything the source did.
#[test]
fn an_offset_past_a_wide_character_is_read_in_utf16() {
    let result = json!({
        "signatures": [{
            "label": "f(🦀: Crab, n: i32)",
            "parameters": [{ "label": [2, 10] }, { "label": [12, 18] }],
        }],
        "activeParameter": 1,
    });

    let signature = from_wire(result).expect("a signature");

    let (start, end) = signature.active.expect("a span");
    assert_eq!(&signature.label[start..end], "n: i32");
}

/// The cursor left the call. Nothing to show, which is how the panel closes.
#[test]
fn nothing_in_a_call_is_nothing_to_show() {
    assert!(from_wire(Value::Null).is_none());
    assert!(from_wire(json!({ "signatures": [] })).is_none());
}

/// A server that says nothing about which parameter is active still has a signature worth
/// showing; it is just shown without anything picked out.
#[test]
fn a_signature_with_no_active_parameter_is_still_a_signature() {
    let result = json!({ "signatures": [{ "label": "f(a, b)" }] });

    let signature = from_wire(result).expect("a signature");

    assert_eq!(signature.label, "f(a, b)");
    assert_eq!(signature.active, None);
}

/// A span the label cannot contain is a server and a client that disagree; showing the
/// signature with nothing highlighted beats highlighting the wrong thing.
#[test]
fn a_span_past_the_end_of_the_label_is_dropped() {
    let result = json!({
        "signatures": [{ "label": "f(a)", "parameters": [{ "label": [2, 99] }] }],
        "activeParameter": 0,
    });

    assert_eq!(from_wire(result).expect("a signature").active, None);
}

#[test]
fn documentation_is_kept_as_markdown_for_the_panel_to_cut() {
    let result = json!({
        "signatures": [{
            "label": "f()",
            "documentation": { "kind": "markdown", "value": "one\n\n`two`\n\nthree\n" },
        }],
    });

    let signature = from_wire(result).expect("a signature");

    assert_eq!(signature.documentation.as_deref(), Some("one\n\n`two`\n\nthree"));
}

/// A stage over `text` at `at`, its server offering signature help, showing one if `shown`.
fn signing(text: &str, at: usize, shown: bool) -> Serving {
    let mut serving = Serving::new(text);
    let caps = Capabilities { signature_help: true, ..Capabilities::default() };
    serving.plugged.plugin().capabilities.insert(serving.server.clone(), caps);
    let window_id = serving.stage.window().id();
    serving.deliver::<BufferOpened>(serving.buffer_id());
    serving.deliver::<WindowOpened>(());
    move_to(&mut serving, at);
    if shown {
        let handle = serving.plugged.plugin().signature_panels[&window_id];
        let (buffer_id, signature) = (serving.buffer_id(), from_wire(answer(0)));
        serving.stage.handle(|ctx| {
            let mode = ctx.focused_widget().mode();
            ctx.reach(handle, move |panel| panel.show(signature, buffer_id, Some(mode)));
        });
        let server = serving.server.clone();
        serving.plugged.plugin().showing_signature.insert(window_id, server);
    }
    let _opened = tests::sent(&mut serving.received);
    serving
}

/// Moves the editor's cursor to `at`, and hands the plugin what that fired.
fn move_to(serving: &mut Serving, at: usize) {
    serving.stage.act::<Editor, _>(|editor, _| editor.set_selection(Selection::point(at)));
    serving.pump();
}

fn asks_for_signatures(outbound: &Outbound) -> bool {
    match outbound {
        Outbound::Request { method, .. } => *method == "textDocument/signatureHelp",
        _ => false,
    }
}

fn signature_questions(serving: &mut Serving) -> usize {
    tests::sent(&mut serving.received).iter().filter(|it| asks_for_signatures(it)).count()
}

#[tokio::test]
async fn saving_as_hides_the_signature_even_when_a_reply_arrives_later() {
    let mut serving = signing("fn main() {\n    compute(1, );\n}\n", 27, true);
    let id = serving.buffer_id();
    let panel = serving.plugged.plugin().signature_panels[&serving.stage.window().id()];
    let visible =
        |serving: &Serving| serving.stage.read_only(|ctx| ctx.read(panel).unwrap().is_about(id));
    serving.stage.type_text("2");
    serving.pump();
    assert!(visible(&serving));
    let Some(Outbound::Request { reply, .. }) =
        tests::sent(&mut serving.received).into_iter().find(asks_for_signatures)
    else {
        panic!("a signature request");
    };

    serving.save_as("other.rs");
    assert!(!visible(&serving));
    reply(Ok(answer(0)));
    serving.pump();
    assert!(!visible(&serving));
}

#[tokio::test]
async fn moving_the_cursor_while_a_signature_shows_asks_the_server_again() {
    let mut serving = signing("fn main() {\n    compute(1, 2);\n}\n", 24, true);

    move_to(&mut serving, 25);

    assert_eq!(signature_questions(&mut serving), 1);
}

#[tokio::test]
async fn moving_the_cursor_with_no_signature_showing_asks_nothing() {
    let mut serving = signing("fn main() {\n    compute(1, 2);\n}\n", 24, false);

    move_to(&mut serving, 25);

    assert_eq!(signature_questions(&mut serving), 0);
}

#[tokio::test]
async fn two_keys_handled_in_one_batch_ask_once_each_about_the_text_the_server_has() {
    let mut serving = signing("fn main() {\n    compute(1, );\n}\n", 27, true);

    serving.stage.type_text("2");
    serving.stage.type_text("3");
    serving.pump();

    let sent = tests::sent(&mut serving.received);
    let asked: Vec<usize> = (0..sent.len()).filter(|at| asks_for_signatures(&sent[*at])).collect();
    let changed =
        sent.iter().rposition(|it| matches!(it, Outbound::Notice(Notice::DidChange { .. })));
    assert_eq!(asked.len(), 2, "one question per key, none for the moves they made");
    let last = asked.last().copied();
    assert!(changed.is_some_and(|changed| last > Some(changed)), "the one that stands, after");
}

#[tokio::test]
async fn a_key_typed_in_a_call_asks_once_and_after_the_server_has_the_key() {
    let mut serving = signing("fn main() {\n    compute(1, );\n}\n", 27, true);

    serving.stage.type_text("2");
    serving.pump();

    let sent = tests::sent(&mut serving.received);
    let asked: Vec<usize> = (0..sent.len()).filter(|at| asks_for_signatures(&sent[*at])).collect();
    let changed =
        sent.iter().position(|it| matches!(it, Outbound::Notice(Notice::DidChange { .. })));
    assert_eq!(asked.len(), 1, "one question for the key and the move it made");
    assert!(changed.is_some_and(|changed| changed < asked[0]), "asked about text it holds");
}
