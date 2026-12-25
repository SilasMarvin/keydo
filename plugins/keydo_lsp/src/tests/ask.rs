use gen_lsp_types::DefinitionRequest;
use gen_lsp_types::HoverRequest;
use gen_lsp_types::TypeDefinitionRequest;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::test::engine::Recorder;
use keydo_core::transaction::Transaction;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

use super::bare_stage;
use super::definition_question;
use super::heard;
use super::hover_question;
use super::key;
use super::sent;
use super::signature_question;
use super::track;
use crate::apply::Origin;
use crate::completion::Question;
use crate::completion::trigger_of;
use crate::servers::Outbound;
use crate::*;

const WINDOW: WindowId = WindowId::new(1);
const OTHER_WINDOW: WindowId = WindowId::new(10);
const THIRD_WINDOW: WindowId = WindowId::new(11);
const BUFFER: BufferId = BufferId::new(1);
const OTHER_BUFFER: BufferId = BufferId::new(2);

struct Silent;

impl DispatchSink for Silent {
    fn dispatch(&self, _message: DispatchMessage) {}
}

fn silent() -> DispatchBus {
    DispatchBus::new(Arc::new(Silent))
}

/// What one server was sent; reading the channel empties it, so both come out of one drain.
fn traffic(received: &mut UnboundedReceiver<Outbound>) -> Traffic {
    let mut traffic = Traffic::default();
    for outbound in sent(received) {
        match outbound {
            Outbound::Request { id, reply, .. } => {
                traffic.asked.push(id);
                traffic.replies.push(reply);
            }
            Outbound::Cancel { id } => traffic.cancelled.push(id),
            _ => {}
        }
    }
    traffic
}

#[derive(Default)]
struct Traffic {
    /// The ids this server was asked under, in order.
    asked: Vec<i64>,
    /// The ids this server was told to forget, in order.
    cancelled: Vec<i64>,
    /// What answers each of `asked`.
    replies: Vec<OnAnswer>,
}

/// Every notification shown to the user.
#[derive(Default)]
struct Shown(std::sync::Mutex<Vec<String>>);

impl DispatchSink for Shown {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        if let Some(notification) = event.payload::<UserNotification>() {
            self.0.lock().expect("not poisoned").push(notification.message.clone());
        }
    }
}

/// What the user is shown when a question to one server is answered with `failure`.
fn shown_for(failure: RequestFailed) -> Vec<String> {
    let server = key("pyright");
    let mut plugin = LspPlugin::default();
    let mut to_server = plugin.servers.connect(server.clone());
    signing(&mut plugin, &server, &[]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![server.clone()]);
    let shown = Arc::new(Shown::default());
    let dispatch = DispatchBus::new(shown.clone());
    plugin
        .ask_one::<SignatureHelpRequest>(
            &dispatch,
            WINDOW,
            BUFFER,
            &server,
            signature_question(),
            |_| Box::new(|_| ()),
        )
        .expect("asked");
    let Some(Outbound::Request { reply, .. }) = sent(&mut to_server).pop() else {
        panic!("the question went to the server");
    };
    reply(Err(failure));
    shown.0.lock().expect("not poisoned").clone()
}

#[test]
fn a_request_the_server_took_down_with_it_is_not_reported_on_its_own() {
    assert_eq!(
        shown_for(RequestFailed::Disconnected { method: "textDocument/signatureHelp".into() }),
        Vec::<String>::new(),
        "the session's end already says the server disconnected"
    );
}

#[test]
fn a_request_the_server_refused_is_reported() {
    let failure = RequestFailed::Server {
        method: "textDocument/signatureHelp".into(),
        code: -32603,
        message: "internal error".into(),
    };
    assert_eq!(
        shown_for(failure),
        ["Could not complete textDocument/signatureHelp: internal error"]
    );
}

/// Asks rust-analyzer what the call in `buffer_id` takes, on behalf of window 1.
fn ask_signature(plugin: &mut LspPlugin, buffer_id: BufferId) -> anyhow::Result<()> {
    ask_signature_from(plugin, WINDOW, buffer_id)
}

/// Asks on behalf of one window, which is what decides whose answer is superseded.
fn ask_signature_from(
    plugin: &mut LspPlugin,
    window_id: WindowId,
    buffer_id: BufferId,
) -> anyhow::Result<()> {
    plugin.ask_one::<SignatureHelpRequest>(
        &silent(),
        window_id,
        buffer_id,
        &key("rust-analyzer"),
        signature_question(),
        |_| Box::new(|_| ()),
    )
}

#[test]
fn only_the_outstanding_question_is_answered_and_only_once() {
    let server = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut to_server = plugin.servers.connect(server.clone());
    signing(&mut plugin, &server, &[]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![server]);
    ask_signature(&mut plugin, BUFFER).expect("asked");
    ask_signature(&mut plugin, BUFFER).expect("asked again");
    let asked = traffic(&mut to_server).asked;

    assert!(!plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[0]), "superseded");
    assert!(plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[1]));
    assert!(!plugin.take_answer(WINDOW, Feature::SignatureHelp, asked[1]), "already answered");
}

#[test]
fn only_the_server_named_is_asked_when_two_offer_it() {
    let (first, second) = (key("pyright"), key("rust-analyzer"));
    let mut plugin = LspPlugin::default();
    let mut to_first = plugin.servers.connect(first.clone());
    let mut to_second = plugin.servers.connect(second.clone());
    signing(&mut plugin, &first, &[]);
    signing(&mut plugin, &second, &[]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);

    ask_signature(&mut plugin, BUFFER).expect("the second one shows signatures");

    assert!(traffic(&mut to_first).asked.is_empty(), "listed first, but not the one named");
    assert_eq!(traffic(&mut to_second).asked.len(), 1);
}

#[test]
fn asking_again_takes_back_the_question_it_replaces() {
    let attached = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(attached.clone());
    signing(&mut plugin, &attached, &[]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

    ask_signature(&mut plugin, BUFFER).expect("asked");
    let first = traffic(&mut received).asked;
    assert_eq!(first.len(), 1);

    ask_signature(&mut plugin, BUFFER).expect("asked again");
    assert_eq!(
        traffic(&mut received).cancelled,
        first,
        "the answer to the first is no longer wanted"
    );
}

#[test]
fn the_first_question_is_not_taken_back() {
    let attached = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(attached.clone());
    signing(&mut plugin, &attached, &[]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

    ask_signature(&mut plugin, BUFFER).expect("asked");

    assert!(traffic(&mut received).cancelled.is_empty(), "nothing was in flight to take back");
}

#[test]
fn one_pane_asking_does_not_take_back_another_pane_s_question() {
    let attached = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(attached.clone());
    signing(&mut plugin, &attached, &[]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![attached.clone()]);
    track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![attached]);

    ask_signature_from(&mut plugin, OTHER_WINDOW, BUFFER).expect("the first pane asks");
    ask_signature_from(&mut plugin, THIRD_WINDOW, OTHER_BUFFER).expect("the second pane asks");

    let traffic = traffic(&mut received);
    assert_eq!(traffic.asked.len(), 2, "both panes are waiting on an answer");
    assert!(
        traffic.cancelled.is_empty(),
        "the second pane's question is not the first pane's question"
    );
}

#[test]
fn a_closing_window_takes_back_what_it_was_waiting_on() {
    let attached = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(attached.clone());
    signing(&mut plugin, &attached, &[]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![attached.clone()]);
    track(&mut plugin, OTHER_BUFFER, "/work/b.rs", vec![attached]);

    ask_signature_from(&mut plugin, OTHER_WINDOW, BUFFER).expect("the first pane asks");
    ask_signature_from(&mut plugin, THIRD_WINDOW, OTHER_BUFFER).expect("the second pane asks");
    let ids = traffic(&mut received).asked;

    plugin.on_window_closed(&OTHER_WINDOW).expect("closes");

    assert_eq!(traffic(&mut received).cancelled, ids[..1], "only the closed pane's question");
    assert_eq!(plugin.in_flight.len(), 1, "the open pane is still waiting");
}

#[test]
fn nothing_is_asked_about_a_file_no_server_watches() {
    let mut plugin = LspPlugin::default();

    let Err(refused) = ask_signature(&mut plugin, BUFFER) else { panic!("nobody is watching it") };

    assert!(
        refused.to_string().contains("No language server is watching this file"),
        "said instead: {refused}"
    );
}

#[test]
fn a_feature_nobody_offers_names_the_feature() {
    let attached = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let mut received = plugin.servers.connect(attached.clone());
    plugin.capabilities.insert(attached.clone(), Capabilities::default());
    track(&mut plugin, BUFFER, "/work/a.rs", vec![attached]);

    let Err(refused) = ask_signature(&mut plugin, BUFFER) else {
        panic!("it cannot show signatures")
    };

    assert!(refused.to_string().contains("signature help"), "said instead: {refused}");
    assert!(traffic(&mut received).asked.is_empty(), "and it was not asked anyway");
}

/// Says `server` can hover.
fn hovering(plugin: &mut LspPlugin, server: &ServerKey) {
    plugin
        .capabilities
        .insert(server.clone(), Capabilities { hover: true, ..Capabilities::default() });
}

/// Two connected servers on buffer 1 that both hover.
fn two_hovering() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let to_first = plugin.servers.connect(first.clone());
    let to_second = plugin.servers.connect(second.clone());
    hovering(&mut plugin, &first);
    hovering(&mut plugin, &second);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
    (plugin, to_first, to_second)
}

/// Asks every server of buffer 1 to hover on behalf of window 1, as the action does.
fn gather_hover(plugin: &mut LspPlugin) -> Delivered<Option<String>> {
    let delivered = Delivered::default();
    let into = Arc::clone(&delivered);
    plugin
        .ask_all::<HoverRequest, _>(
            WINDOW,
            BUFFER,
            hover_question(),
            |_, result| hover::contents_of(result),
            move |gathered| into.lock().expect("not poisoned").push(gathered),
        )
        .expect("asked");
    delivered
}

fn prose(text: &str) -> Value {
    json!({ "contents": text })
}

#[test]
fn every_server_that_hovers_is_asked() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();

    gather_hover(&mut plugin);

    assert_eq!(traffic(&mut to_first).asked.len(), 1);
    assert_eq!(traffic(&mut to_second).asked.len(), 1);
}

#[test]
fn the_first_server_with_something_to_say_is_shown_even_when_it_answers_second() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();
    let delivered = gather_hover(&mut plugin);

    reply_of(&mut to_second)(Ok(prose("from ruff")));
    reply_of(&mut to_first)(Ok(prose("from pyright")));

    let gathered = only(&delivered);
    assert_eq!(hover::first_with_content(&gathered.answers), Some("from pyright"));
}

#[test]
fn a_hovering_server_with_nothing_to_say_is_passed_over_for_the_next() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();
    let delivered = gather_hover(&mut plugin);

    reply_of(&mut to_first)(Ok(prose("  \n")));
    reply_of(&mut to_second)(Ok(prose("from ruff")));

    let gathered = only(&delivered);
    assert_eq!(hover::first_with_content(&gathered.answers), Some("from ruff"));
}

#[test]
fn a_hover_nobody_had_anything_for_shows_and_says_nothing() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();
    let delivered = gather_hover(&mut plugin);

    reply_of(&mut to_first)(Ok(Value::Null));
    reply_of(&mut to_second)(Ok(prose("")));

    let gathered = only(&delivered);
    assert_eq!(hover::first_with_content(&gathered.answers), None);
    assert!(gathered.why_unanswered().is_none(), "hovering over nothing is not an error");
}

#[test]
fn a_hover_nobody_had_anything_for_reports_a_server_that_refused() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();
    let delivered = gather_hover(&mut plugin);

    reply_of(&mut to_first)(Ok(Value::Null));
    reply_of(&mut to_second)(Err(RequestFailed::Server {
        method: "textDocument/hover".into(),
        code: -32603,
        message: "internal error".into(),
    }));

    let gathered = only(&delivered);
    assert_eq!(hover::first_with_content(&gathered.answers), None);
    let said = gathered.why_unanswered().expect("something is said");
    assert_eq!(said.message, "Could not complete textDocument/hover: internal error");
}

#[test]
fn hovering_again_drops_the_answers_to_the_hover_it_replaces() {
    let (mut plugin, mut to_first, mut to_second) = two_hovering();
    let superseded = gather_hover(&mut plugin);
    let mut old_first = traffic(&mut to_first);
    let mut old_second = traffic(&mut to_second);

    let _current = gather_hover(&mut plugin);

    assert_eq!(traffic(&mut to_first).cancelled, old_first.asked);
    assert_eq!(traffic(&mut to_second).cancelled, old_second.asked);
    old_first.replies.remove(0)(Ok(prose("already on its way")));
    old_second.replies.remove(0)(Err(RequestFailed::Cancelled));
    assert!(!plugin.take_gathered(Feature::Hover, WINDOW, only(&superseded).id));
}

/// Says `server` can find definitions.
fn defining(plugin: &mut LspPlugin, server: &ServerKey) {
    plugin
        .capabilities
        .insert(server.clone(), Capabilities { definition: true, ..Capabilities::default() });
}

/// Every finished gather, as delivered.
type Delivered<T = Value> = Arc<std::sync::Mutex<Vec<Gathered<T>>>>;

/// Asks every server of buffer 1 for a definition on behalf of `window_id`, keeping each
/// server's answer as it came.
fn gather_definition(plugin: &mut LspPlugin, window_id: WindowId) -> Delivered {
    let delivered = Delivered::default();
    let into = Arc::clone(&delivered);
    plugin
        .ask_all::<DefinitionRequest, _>(
            window_id,
            BUFFER,
            definition_question(),
            |_, result| result,
            move |gathered| into.lock().expect("not poisoned").push(gathered),
        )
        .expect("asked");
    delivered
}

/// The one gather delivered so far.
fn only<T>(delivered: &Delivered<T>) -> Gathered<T> {
    let mut delivered = delivered.lock().expect("not poisoned");
    assert_eq!(delivered.len(), 1, "one gather finished");
    delivered.pop().expect("one")
}

/// The reply to the one request a server was sent.
fn reply_of(received: &mut UnboundedReceiver<Outbound>) -> OnAnswer {
    let mut replies = traffic(received).replies;
    assert_eq!(replies.len(), 1, "asked once");
    replies.remove(0)
}

fn refused() -> RequestFailed {
    RequestFailed::Server {
        method: "textDocument/definition".into(),
        code: -32603,
        message: "internal error".into(),
    }
}

/// Two connected servers on buffer 1 that both find definitions.
fn two_defining() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let to_first = plugin.servers.connect(first.clone());
    let to_second = plugin.servers.connect(second.clone());
    defining(&mut plugin, &first);
    defining(&mut plugin, &second);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
    (plugin, to_first, to_second)
}

#[test]
fn every_server_that_finds_definitions_is_asked() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();

    gather_definition(&mut plugin, WINDOW);

    assert_eq!(traffic(&mut to_first).asked.len(), 1);
    assert_eq!(traffic(&mut to_second).asked.len(), 1);
}

#[test]
fn answers_come_in_configured_order_whichever_arrives_first() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);

    reply_of(&mut to_second)(Ok(json!("second")));
    assert!(delivered.lock().expect("not poisoned").is_empty(), "the first is still out");
    reply_of(&mut to_first)(Ok(json!("first")));

    let gathered = only(&delivered);
    assert_eq!(
        gathered.answers,
        [(key("pyright"), json!("first")), (key("ruff"), json!("second"))]
    );
    assert!(gathered.failures.is_empty());
}

#[test]
fn one_server_failing_still_delivers_the_other() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);

    reply_of(&mut to_first)(Err(refused()));
    reply_of(&mut to_second)(Ok(json!("second")));

    let gathered = only(&delivered);
    assert_eq!(gathered.answers, [(key("ruff"), json!("second"))]);
    assert_eq!(gathered.failures.len(), 1);
    assert_eq!(gathered.failures[0].0, key("pyright"));
}

#[test]
fn a_server_that_has_already_gone_does_not_end_the_gather_early() {
    let (gone, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let mut to_second = plugin.servers.connect(second.clone());
    defining(&mut plugin, &gone);
    defining(&mut plugin, &second);
    track(&mut plugin, BUFFER, "/work/a.py", vec![gone.clone(), second]);

    let delivered = gather_definition(&mut plugin, WINDOW);
    assert!(
        delivered.lock().expect("not poisoned").is_empty(),
        "the gone server replied while it was asked, and the other is still out"
    );
    reply_of(&mut to_second)(Ok(json!("second")));

    let gathered = only(&delivered);
    assert_eq!(gathered.answers, [(key("ruff"), json!("second"))]);
    assert!(matches!(gathered.failures[..], [(ref server, RequestFailed::Disconnected { .. })]
            if *server == gone));
}

#[test]
fn nothing_found_with_a_failure_reports_the_failure() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);

    reply_of(&mut to_first)(Ok(Value::Null));
    reply_of(&mut to_second)(Err(refused()));

    let said = only(&delivered).why_empty("No definition found").expect("something is said");
    assert_eq!(said.message, "Could not complete textDocument/definition: internal error");
}

#[test]
fn nothing_found_by_every_server_says_so() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);

    reply_of(&mut to_first)(Ok(Value::Null));
    reply_of(&mut to_second)(Ok(Value::Null));

    let said = only(&delivered).why_empty("No definition found").expect("something is said");
    assert_eq!(said.message, "No definition found");
}

#[test]
fn nothing_found_while_a_server_is_still_starting_says_so() {
    // Named for this test alone: server states are shared by every test.
    let (starting, second) = (key("gather-still-starting"), key("ruff"));
    status::server_states().set(starting.clone(), status::SessionId(0), status::State::Starting);
    let mut plugin = LspPlugin::default();
    let mut to_second = plugin.servers.connect(second.clone());
    defining(&mut plugin, &second);
    track(&mut plugin, BUFFER, "/work/a.py", vec![starting.clone(), second]);

    let delivered = gather_definition(&mut plugin, WINDOW);
    reply_of(&mut to_second)(Ok(Value::Null));
    status::server_states().remove(&starting, status::SessionId(0));

    let said = only(&delivered).why_empty("No definition found").expect("something is said");
    assert_eq!(said.message, "gather-still-starting is still starting");
}

#[test]
fn asking_again_takes_back_every_server_s_question_and_drops_the_old_answers() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let superseded = gather_definition(&mut plugin, WINDOW);
    let mut old_first = traffic(&mut to_first);
    let mut old_second = traffic(&mut to_second);

    let current = gather_definition(&mut plugin, WINDOW);

    let mut new_first = traffic(&mut to_first);
    let mut new_second = traffic(&mut to_second);
    assert_eq!(new_first.cancelled, old_first.asked);
    assert_eq!(new_second.cancelled, old_second.asked);
    old_first.replies.remove(0)(Err(RequestFailed::Cancelled));
    old_second.replies.remove(0)(Ok(json!("already on its way")));
    let superseded = only(&superseded);
    assert!(!plugin.take_gathered(Feature::Definition, WINDOW, superseded.id), "superseded");

    new_first.replies.remove(0)(Ok(Value::Null));
    new_second.replies.remove(0)(Ok(Value::Null));
    let current = only(&current);
    assert!(plugin.take_gathered(Feature::Definition, WINDOW, current.id));
    assert!(!plugin.take_gathered(Feature::Definition, WINDOW, current.id), "already answered");
}

#[test]
fn asking_for_a_type_takes_back_the_question_about_the_definition() {
    let server = key("pyright");
    let recorder = Arc::new(Recorder::default());
    let mut stage = bare_stage(&recorder);
    let shown = stage.buffer().id();
    let mut plugin = LspPlugin::default();
    let mut to_server = plugin.servers.connect(server.clone());
    let offered =
        Capabilities { definition: true, type_definition: true, ..Capabilities::default() };
    plugin.capabilities.insert(server.clone(), offered);
    track(&mut plugin, shown, "/work/a.py", vec![server]);

    stage.handle(|ctx| plugin.goto::<DefinitionRequest>(&(), ctx)).expect("asked");
    let mut definition = traffic(&mut to_server);
    stage.handle(|ctx| plugin.goto::<TypeDefinitionRequest>(&(), ctx)).expect("asked");
    let mut of_type = traffic(&mut to_server);

    assert_eq!(of_type.cancelled, definition.asked);
    definition.replies.remove(0)(Ok(Value::Null));
    of_type.replies.remove(0)(Ok(Value::Null));
    for resolved in heard::<GotoResolved>(&recorder) {
        stage.handle(|ctx| plugin.on_goto_resolved(&resolved, ctx)).expect("handled");
    }
    let said: Vec<String> =
        heard::<UserNotification>(&recorder).into_iter().map(|said| said.message).collect();
    assert_eq!(said, ["No type definition found"], "the definition's answer is dropped");
}

#[test]
fn a_closing_window_drops_the_answers_it_was_gathering() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);
    let mut first = traffic(&mut to_first);
    let mut second = traffic(&mut to_second);

    plugin.on_window_closed(&WINDOW).expect("closes");

    assert_eq!(traffic(&mut to_first).cancelled, first.asked);
    assert_eq!(traffic(&mut to_second).cancelled, second.asked);
    first.replies.remove(0)(Err(RequestFailed::Cancelled));
    second.replies.remove(0)(Err(RequestFailed::Cancelled));
    assert!(!plugin.take_gathered(Feature::Definition, WINDOW, only(&delivered).id));
}

#[test]
fn asking_where_no_server_watches_still_drops_the_answers_being_gathered() {
    let (mut plugin, mut to_first, mut to_second) = two_defining();
    let delivered = gather_definition(&mut plugin, WINDOW);
    let mut first = traffic(&mut to_first);
    let mut second = traffic(&mut to_second);

    let refused = plugin.ask_all::<DefinitionRequest, _>(
        WINDOW,
        OTHER_BUFFER,
        definition_question(),
        |_, result| result,
        |_: Gathered<Value>| panic!("nothing was asked"),
    );

    assert!(refused.is_err(), "buffer 2 has no server");
    assert_eq!(traffic(&mut to_first).cancelled, first.asked);
    assert_eq!(traffic(&mut to_second).cancelled, second.asked);
    first.replies.remove(0)(Ok(json!([])));
    second.replies.remove(0)(Err(RequestFailed::Cancelled));
    assert!(!plugin.take_gathered(Feature::Definition, WINDOW, only(&delivered).id));
}

/// Says `server` completes, and after which characters on their own.
fn completing(plugin: &mut LspPlugin, server: &ServerKey, triggers: &[&str]) {
    let completion_triggers = triggers.iter().map(|t| t.to_string()).collect();
    let caps = Capabilities { completion: true, completion_triggers, ..Capabilities::default() };
    plugin.capabilities.insert(server.clone(), caps);
}

/// Asks for completions on behalf of window 1 as a keystroke typing `text` would.
fn ask_completion_after(plugin: &mut LspPlugin, dispatch: &DispatchBus, text: &str) {
    let asked = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 0 };
    let question = Question { anchor: None, asked, cursor: 0 };
    let position = Position { line: 0, character: 0 };
    plugin.ask_completion_at(dispatch, WINDOW, BUFFER, position, trigger_of(text), question);
}

/// Two connected servers on buffer 1 that complete names; only the second lists `.`.
fn two_completing() -> (LspPlugin, UnboundedReceiver<Outbound>, UnboundedReceiver<Outbound>) {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let to_first = plugin.servers.connect(first.clone());
    let to_second = plugin.servers.connect(second.clone());
    completing(&mut plugin, &first, &[]);
    completing(&mut plugin, &second, &["."]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first, second]);
    (plugin, to_first, to_second)
}

/// Every completion answer dispatched, as who sent it, its id and how many items, and every
/// notification shown.
#[derive(Default)]
struct Heard {
    completions: std::sync::Mutex<Vec<(String, i64, usize)>>,
    shown: std::sync::Mutex<Vec<String>>,
}

impl DispatchSink for Heard {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        if let Some(answer) = event.payload::<CompletionResolved>() {
            let heard = (answer.server.name.clone(), answer.asked_id, answer.items.len());
            self.completions.lock().expect("not poisoned").push(heard);
        }
        if let Some(notification) = event.payload::<UserNotification>() {
            self.shown.lock().expect("not poisoned").push(notification.message.clone());
        }
    }
}

#[test]
fn a_completion_trigger_only_the_second_server_lists_asks_only_the_second() {
    let (mut plugin, mut to_first, mut to_second) = two_completing();

    ask_completion_after(&mut plugin, &silent(), ".");

    assert!(traffic(&mut to_first).asked.is_empty(), "it did not name `.`");
    assert_eq!(traffic(&mut to_second).asked.len(), 1);
}

#[test]
fn a_name_character_asks_every_server_that_completes() {
    let (mut plugin, mut to_first, mut to_second) = two_completing();

    ask_completion_after(&mut plugin, &silent(), "a");

    assert_eq!(traffic(&mut to_first).asked.len(), 1);
    assert_eq!(traffic(&mut to_second).asked.len(), 1);
}

#[test]
fn asking_for_completions_takes_back_every_server_s_last_question() {
    let (mut plugin, mut to_first, mut to_second) = two_completing();
    ask_completion_after(&mut plugin, &silent(), "a");
    let mut first = traffic(&mut to_first);
    let second = traffic(&mut to_second);

    ask_completion_after(&mut plugin, &silent(), ".");

    let first_now = traffic(&mut to_first);
    assert!(first_now.asked.is_empty(), "it did not name `.`");
    assert_eq!(first_now.cancelled, first.asked, "its old answer would land otherwise");
    assert_eq!(traffic(&mut to_second).cancelled, second.asked);
    first.replies.remove(0)(Err(RequestFailed::Cancelled));
    assert!(!plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]), "taken back");
}

#[test]
fn a_completion_question_no_server_takes_still_takes_back_the_last() {
    let (mut plugin, mut to_first, mut to_second) = two_completing();
    ask_completion_after(&mut plugin, &silent(), "a");
    let first = traffic(&mut to_first);
    let second = traffic(&mut to_second);

    ask_completion_after(&mut plugin, &silent(), "(");

    assert_eq!(traffic(&mut to_first).cancelled, first.asked, "nobody lists `(`");
    assert_eq!(traffic(&mut to_second).cancelled, second.asked);
    assert!(!plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]), "taken back");
}

#[test]
fn a_failing_completion_server_says_nothing_and_its_question_is_answered() {
    let server = key("pyright");
    let mut plugin = LspPlugin::default();
    let mut to_server = plugin.servers.connect(server.clone());
    completing(&mut plugin, &server, &[]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![server]);
    let heard = Arc::new(Heard::default());

    ask_completion_after(&mut plugin, &DispatchBus::new(heard.clone()), "a");
    let mut asked = traffic(&mut to_server);
    asked.replies.remove(0)(Err(RequestFailed::Server {
        method: "textDocument/completion".into(),
        code: -32603,
        message: "internal error".into(),
    }));

    assert!(heard.shown.lock().expect("not poisoned").is_empty(), "no toast per keystroke");
    let answers = heard.completions.lock().expect("not poisoned").clone();
    assert_eq!(answers, [("pyright".to_string(), asked.asked[0], 0)], "an empty answer");
    assert!(plugin.take_answer(WINDOW, Feature::Completion, asked.asked[0]));
    assert!(plugin.in_flight.is_empty());
}

/// Taking one server's answer, empty or not, cancels nothing: the other's is still taken.
#[test]
fn taking_one_server_s_answer_leaves_the_other_s_question_out() {
    let (mut plugin, mut to_first, mut to_second) = two_completing();
    let heard = Arc::new(Heard::default());
    ask_completion_after(&mut plugin, &DispatchBus::new(heard.clone()), "a");
    let mut first = traffic(&mut to_first);
    let mut second = traffic(&mut to_second);

    first.replies.remove(0)(Ok(json!([])));
    assert!(plugin.take_answer(WINDOW, Feature::Completion, first.asked[0]));
    second.replies.remove(0)(Ok(json!([{ "label": "append" }])));

    assert!(traffic(&mut to_second).cancelled.is_empty());
    assert!(plugin.take_answer(WINDOW, Feature::Completion, second.asked[0]));
    let answers = heard.completions.lock().expect("not poisoned").clone();
    assert_eq!(
        answers,
        [("pyright".to_string(), first.asked[0], 0), ("ruff".to_string(), second.asked[0], 1)]
    );
}

/// Says `server` shows signatures, opened by `triggers`.
fn signing(plugin: &mut LspPlugin, server: &ServerKey, triggers: &[&str]) {
    let signature_triggers = triggers.iter().map(|t| t.to_string()).collect();
    let caps = Capabilities { signature_help: true, signature_triggers, ..Capabilities::default() };
    plugin.capabilities.insert(server.clone(), caps);
}

/// `text` typed at the end of `buffer_id` in window 1.
fn typing(buffer_id: BufferId, text: &str) -> BufferEdit {
    let start = Rope::from_str("max");
    let txn = Transaction::change(&start, [(3, 3, Some(text.into()))].into_iter());
    BufferEdit::new(
        buffer_id,
        txn.changes().clone(),
        1,
        Some(WINDOW),
        Some(ModeId::new("test.insert")),
    )
}

/// Asks `server` about the call being typed, as `ask_signature_help` does once it has a
/// cursor, and hands back the id it was asked under.
fn ask_signature_of(plugin: &mut LspPlugin, server: &ServerKey) -> i64 {
    let mut asked = None;
    plugin
        .ask_one::<SignatureHelpRequest>(
            &silent(),
            WINDOW,
            BUFFER,
            server,
            signature_question(),
            |id| {
                asked = Some(id);
                Box::new(|_| ())
            },
        )
        .expect("asked");
    asked.expect("an id")
}

/// `server`'s answer to the question asked under `asked_id`, naming a call.
fn signature_from(server: &ServerKey, asked_id: i64) -> ResolvedSignature {
    let signature = signature::Signature {
        label: "max(a, b)".into(),
        active: None,
        documentation: None,
        language: None,
    };
    ResolvedSignature {
        asked_id,
        server: server.clone(),
        buffer_id: BUFFER,
        signature: Some(signature),
        typed_in: Some(ModeId::new("test.insert")),
    }
}

#[test]
fn a_signature_trigger_only_the_second_server_lists_opens_on_the_second_and_stays_there() {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let _to_second = plugin.servers.connect(second.clone());
    signing(&mut plugin, &first, &["<"]);
    signing(&mut plugin, &second, &["("]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);

    let opening = plugin.signature_server(&typing(BUFFER, "("), false).expect("a `(` asks");
    assert_eq!(opening, second, "only the second named `(`");
    let asked_id = ask_signature_of(&mut plugin, &opening);
    assert!(plugin.hear_signature(WINDOW, &signature_from(&opening, asked_id)));

    assert_eq!(
        plugin.signature_server(&typing(BUFFER, "1"), true),
        Some(second),
        "the argument being typed is asked of the server showing the call"
    );
}

#[test]
fn an_open_signature_keeps_its_server_for_triggers_it_names() {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let _to_second = plugin.servers.connect(second.clone());
    signing(&mut plugin, &first, &["(", "<"]);
    signing(&mut plugin, &second, &["("]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);
    let asked_id = ask_signature_of(&mut plugin, &second);
    assert!(plugin.hear_signature(WINDOW, &signature_from(&second, asked_id)));

    assert_eq!(
        plugin.signature_server(&typing(BUFFER, "("), true),
        Some(second),
        "both name `(`, and the second is showing the call"
    );
    assert_eq!(
        plugin.signature_server(&typing(BUFFER, "<"), true),
        Some(first),
        "only the first names `<`"
    );
}

#[test]
fn a_closed_signature_panel_no_longer_steers_triggers() {
    let (first, second) = (key("pyright"), key("ruff"));
    let mut plugin = LspPlugin::default();
    let _to_second = plugin.servers.connect(second.clone());
    signing(&mut plugin, &first, &["("]);
    signing(&mut plugin, &second, &["(", "<"]);
    track(&mut plugin, BUFFER, "/work/a.py", vec![first.clone(), second.clone()]);
    let asked_id = ask_signature_of(&mut plugin, &second);
    assert!(plugin.hear_signature(WINDOW, &signature_from(&second, asked_id)));

    // Left behind when the panel closed itself, on Esc say.
    assert_eq!(plugin.signature_server(&typing(BUFFER, "("), false), Some(first));
    assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), false), None);
}

#[test]
fn a_signature_server_the_edited_buffer_lacks_is_not_asked() {
    let (rust, typescript) = (key("rust-analyzer"), key("tsserver"));
    let mut plugin = LspPlugin::default();
    let _to_rust = plugin.servers.connect(rust.clone());
    signing(&mut plugin, &rust, &["("]);
    signing(&mut plugin, &typescript, &["("]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![rust.clone()]);
    track(&mut plugin, OTHER_BUFFER, "/work/b.ts", vec![typescript.clone()]);
    let asked_id = ask_signature_of(&mut plugin, &rust);
    assert!(plugin.hear_signature(WINDOW, &signature_from(&rust, asked_id)));

    // Whatever the panel says, rust-analyzer does not serve this file.
    assert_eq!(plugin.signature_server(&typing(OTHER_BUFFER, "("), true), Some(typescript));
}

#[test]
fn nothing_asks_about_a_call_until_a_trigger_opens_one() {
    let server = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    signing(&mut plugin, &server, &["("]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![server]);

    assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), false), None);
}

#[test]
fn a_superseded_signature_answer_is_dropped() {
    let server = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let _to_server = plugin.servers.connect(server.clone());
    signing(&mut plugin, &server, &["("]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![server.clone()]);

    let superseded = ask_signature_of(&mut plugin, &server);
    let current = ask_signature_of(&mut plugin, &server);

    assert!(!plugin.hear_signature(WINDOW, &signature_from(&server, superseded)));
    assert!(plugin.showing_signature.is_empty(), "it opened nothing");
    assert!(plugin.hear_signature(WINDOW, &signature_from(&server, current)));
    assert!(!plugin.hear_signature(WINDOW, &signature_from(&server, current)), "already answered");
}

#[test]
fn asking_another_server_takes_back_the_question_the_first_still_has() {
    let (first, second) = (key("first"), key("second"));
    let mut plugin = LspPlugin::default();
    let mut to_first = plugin.servers.connect(first.clone());
    let _to_second = plugin.servers.connect(second.clone());
    signing(&mut plugin, &first, &["("]);
    signing(&mut plugin, &second, &["<"]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![first.clone(), second.clone()]);

    let superseded = ask_signature_of(&mut plugin, &first);
    let current = ask_signature_of(&mut plugin, &second);

    assert_eq!(traffic(&mut to_first).cancelled, [superseded]);
    assert!(!plugin.hear_signature(WINDOW, &signature_from(&first, superseded)));
    assert!(plugin.hear_signature(WINDOW, &signature_from(&second, current)));
}

#[test]
fn a_server_that_goes_stops_being_asked_about_the_call_it_showed() {
    let server = key("rust-analyzer");
    let mut plugin = LspPlugin::default();
    let _to_server = plugin.servers.connect(server.clone());
    signing(&mut plugin, &server, &["("]);
    track(&mut plugin, BUFFER, "/work/a.rs", vec![server.clone()]);
    let asked_id = ask_signature_of(&mut plugin, &server);
    assert!(plugin.hear_signature(WINDOW, &signature_from(&server, asked_id)));

    plugin.forget(&server);

    assert_eq!(plugin.signature_server(&typing(BUFFER, "1"), true), None, "its panel still up");
}
