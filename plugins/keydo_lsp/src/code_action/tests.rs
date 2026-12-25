use std::sync::Arc;
use std::sync::Mutex;

use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use serde_json::json;

use super::*;
use crate::servers::Outbound;
use crate::tests::sent;
use crate::wire::capabilities::Capabilities;

const BUFFER: BufferId = BufferId::new(1);
const OTHER_BUFFER: BufferId = BufferId::new(2);

fn server(name: &str) -> ServerKey {
    ServerKey { name: name.into(), root: "/w".into() }
}

fn command(name: &str) -> Command {
    Command { title: "Run".into(), command: name.into(), ..Command::default() }
}

/// A diagnostic an action can say it fixes.
fn unused() -> Value {
    json!({
        "range": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 1 },
        },
        "message": "unused import",
    })
}

fn wire_edit(uri: &str) -> Value {
    json!({
        "changes": {
            uri: [{
                "range": { "start": { "line": 0, "character": 0 },
                           "end": { "line": 0, "character": 0 } },
                "newText": "use std::collections::HashMap;\n",
            }]
        }
    })
}

#[test]
fn an_action_that_came_with_its_edit_keeps_it() {
    let result = json!([
        { "title": "Import `HashMap`", "kind": "quickfix", "edit": wire_edit("file:///w/a.rs") },
    ]);

    let offered = offered_from(&server("stub"), result);

    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].title, "Import `HashMap`");
    assert_eq!(offered[0].edit.as_ref().expect("an edit").changes.len(), 1);
}

#[test]
fn an_action_waiting_to_be_resolved_is_offered_anyway() {
    let result = json!([{
        "title": "Import `HashMap`",
        "kind": "quickfix",
        "data": { "id": "auto_import:QuickFix:0", "version": 3 },
    }]);

    let offered = offered_from(&server("stub"), result);

    assert_eq!(offered.len(), 1);
    assert!(offered[0].edit.is_none(), "nothing to apply yet");
}

#[test]
fn resolving_hands_the_action_back_exactly_as_it_arrived() {
    let action = json!({
        "title": "Import `HashMap`",
        "kind": "quickfix",
        "data": { "id": "auto_import:QuickFix:0", "codeActionParams": { "nested": true } },
    });

    let offered = offered_from(&server("stub"), json!([action.clone()]));

    assert_eq!(json!(offered[0].resolve), action);
}

#[test]
fn a_resolved_action_gives_up_its_edit() {
    let answer = json!({ "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") });

    let (edit, command) = resolution_of(answer, None).expect("doable");

    assert_eq!(edit.expect("an edit").changes.len(), 1);
    assert!(command.is_none());
}

#[test]
fn a_resolved_action_can_be_a_command_instead() {
    let answer = json!({
        "title": "Run test",
        "command": { "title": "Run", "command": "stub.run", "arguments": [1, "two"] },
    });

    let (edit, command) = resolution_of(answer, None).expect("doable");

    assert!(edit.is_none());
    let command = command.expect("a command");
    assert_eq!(command.command, "stub.run");
    assert_eq!(command.arguments, Some(vec![json!(1), json!("two")]));
}

#[test]
fn a_resolved_action_can_be_an_edit_and_a_command() {
    let answer = json!({
        "title": "Both",
        "edit": wire_edit("file:///w/a.rs"),
        "command": { "title": "Run", "command": "stub.after" },
    });

    let (edit, command) = resolution_of(answer, None).expect("doable");

    assert!(edit.is_some());
    assert!(command.is_some());
}

#[test]
fn a_resolve_that_leaves_the_command_out_keeps_the_one_offered() {
    let offered = command("stub.offered");

    let (edit, command) = resolution_of(json!({ "title": "x" }), Some(&offered)).expect("doable");

    assert!(edit.is_none());
    assert_eq!(command, Some(offered));
}

#[test]
fn a_resolve_with_nothing_to_do_or_an_unreadable_edit_says_why() {
    let nothing = resolution_of(json!({ "title": "x", "edit": {} }), None);
    let elsewhere = json!({ "documentChanges": [{ "kind": "create", "uri": "untitled:x" }] });
    let unreadable = resolution_of(json!({ "title": "x", "edit": elsewhere }), None);

    assert!(nothing.is_err(), "an edit that changes nothing is nothing to do");
    assert!(unreadable.expect_err("refused").contains("cannot be read"));
}

#[test]
fn a_resolve_answer_that_is_not_a_code_action_is_refused() {
    let unreadable = resolution_of(json!({ "title": 7 }), Some(&command("stub.offered")));

    assert!(unreadable.expect_err("refused").contains("could not read"));
}

fn pending(produced: &[(BufferId, u64)]) -> PendingCommand {
    PendingCommand {
        server: ServerKey { name: "stub".into(), root: "/w".into() },
        command: command("stub.after"),
        awaiting: produced.iter().copied().collect(),
    }
}

#[test]
fn a_command_waits_for_the_version_its_own_edit_produced() {
    let mut pending = pending(&[(BUFFER, 5), (OTHER_BUFFER, 9)]);

    assert_eq!(
        pending.heard(OTHER_BUFFER, 5),
        Heard::Waiting,
        "another buffer at the same version"
    );
    assert_eq!(pending.heard(BUFFER, 5), Heard::Waiting, "one of two told");
    assert_eq!(pending.heard(OTHER_BUFFER, 9), Heard::Ready);
}

#[test]
fn another_version_of_the_same_buffer_is_not_taken_for_the_actions_edit() {
    let mut pending = pending(&[(BUFFER, 5)]);

    assert_eq!(pending.heard(BUFFER, 4), Heard::Waiting, "an edit made before the action's");
    assert_eq!(pending.heard(BUFFER, 6), Heard::Waiting, "an edit made after it");
    assert_eq!(pending.heard(BUFFER, 5), Heard::Ready);
}

#[test]
fn the_order_the_server_offered_them_in_is_kept() {
    let result = json!([
        { "title": "first", "edit": wire_edit("file:///w/a.rs") },
        { "title": "second", "edit": wire_edit("file:///w/b.rs") },
        { "title": "third", "edit": wire_edit("file:///w/c.rs") },
    ]);

    let titles: Vec<String> =
        offered_from(&server("stub"), result).into_iter().map(|offered| offered.title).collect();

    assert_eq!(titles, ["first", "second", "third"]);
}

#[test]
fn a_bare_command_and_an_action_carrying_one_are_both_offered() {
    let result = json!([
        { "title": "Run test", "command": "stub.runSingle", "arguments": [7] },
        {
            "title": "Import `HashMap`",
            "edit": wire_edit("file:///w/a.rs"),
            "command": { "title": "hints", "command": "stub.triggerParameterHints" },
        },
    ]);

    let offered = offered_from(&server("stub"), result);

    assert_eq!(offered.len(), 2);
    assert!(offered[0].edit.is_none(), "a bare command has no edit of its own");
    let command = offered[0].command.as_ref().expect("a command");
    assert_eq!(command.command, "stub.runSingle");
    assert_eq!(command.arguments.as_ref().map(Vec::len), Some(1));
    assert!(offered[1].edit.is_some(), "and the action keeps its edit");
    assert!(offered[1].command.is_some(), "and the command it also runs");
}

#[test]
fn an_action_with_a_command_and_something_to_resolve_is_still_offered() {
    let result = json!([{
        "title": "Extract into function",
        "command": { "title": "Run", "command": "rust-analyzer.rename" },
        "data": { "id": "extract_function:0" },
    }]);

    assert_eq!(offered_from(&server("stub"), result).len(), 1);
}

fn offered(action: Value) -> Offered {
    offered_from(&server("stub"), json!([action])).pop().expect("offered")
}

#[test]
fn an_action_with_a_command_and_something_to_resolve_is_resolved_first() {
    let chosen = offered(json!({
        "title": "Extract into function",
        "command": { "title": "Run", "command": "stub.rename" },
        "data": { "id": "extract_function:0" },
    }));

    assert_eq!(next_step(&chosen, true), Step::Resolve, "its edit comes back resolved");
    assert_eq!(next_step(&chosen, false), Step::Perform, "or the command runs alone");
}

#[test]
fn a_bare_command_runs_without_being_resolved() {
    let chosen = offered(json!({ "title": "Run test", "command": "stub.run", "data": 1 }));

    assert_eq!(next_step(&chosen, true), Step::Perform);
}

#[test]
fn an_action_with_nothing_to_do_and_no_way_to_resolve_it_is_refused() {
    let chosen = offered(json!({ "title": "Later", "data": { "id": 3 } }));

    assert_eq!(next_step(&chosen, false), Step::Refuse);
}

#[test]
fn an_action_that_only_runs_a_command_is_offered_and_not_resolved() {
    let chosen = offered(
        json!({ "title": "Organize", "command": { "title": "Run", "command": "stub.org" } }),
    );

    assert!(chosen.command.is_some());
    assert_eq!(next_step(&chosen, true), Step::Perform, "there is nothing to fill in");
}

#[test]
fn an_action_the_server_could_not_carry_out_is_not_offered() {
    let (plugin, _) = running(true);
    let runs =
        offered(json!({ "title": "a", "command": { "title": "Run", "command": "stub.known" } }));
    let cannot =
        offered(json!({ "title": "b", "command": { "title": "Run", "command": "stub.unknown" } }));

    assert!(plugin.can_do(&runs));
    assert!(!plugin.can_do(&cannot));
}

/// A plugin whose one server runs `stub.known` and nothing else.
fn running(known: bool) -> (LspPlugin, ServerKey) {
    let server = server("stub");
    let mut plugin = LspPlugin::default();
    let caps = Capabilities {
        execute_command: known,
        commands: vec!["stub.known".into()],
        ..Default::default()
    };
    plugin.capabilities.insert(server.clone(), caps);
    (plugin, server)
}

#[test]
fn a_command_the_server_runs_is_sent() {
    let (plugin, server) = running(true);
    let known = Command { arguments: Some(vec![json!(1)]), ..command("stub.known") };

    assert!(plugin.runs(&server, false, Some(&known)).expect("runnable"));
}

#[test]
fn an_action_that_is_only_a_command_the_server_cannot_run_fails_out_loud() {
    let (plugin, server) = running(true);
    let unknown = command("stub.unknown");

    assert!(plugin.runs(&server, false, Some(&unknown)).is_err());
    assert!(running(false).0.runs(&server, false, Some(&unknown)).is_err());
}

#[test]
fn a_command_the_server_cannot_run_is_skipped_when_the_edit_was_the_action() {
    let (plugin, server) = running(false);
    assert!(!plugin.runs(&server, true, Some(&command("stub.known"))).expect("fine"));
}

/// A plugin whose servers each resolve actions, and run `stub.known` when `runs` says so.
fn serving(servers: &[(&str, bool)]) -> LspPlugin {
    let mut plugin = LspPlugin::default();
    for &(name, runs) in servers {
        let caps = Capabilities {
            code_action_resolve: true,
            execute_command: runs,
            commands: vec!["stub.known".into()],
            ..Default::default()
        };
        plugin.capabilities.insert(server(name), caps);
    }
    plugin
}

fn titles(offered: &[Offered]) -> Vec<&str> {
    offered.iter().map(|offer| offer.title.as_str()).collect()
}

#[test]
fn every_servers_actions_are_sorted_by_kind_with_bare_commands_among_the_kindless() {
    let plugin = serving(&[("pyright", true), ("ruff", true)]);
    let edit = wire_edit("file:///w/a.py");
    let first = json!([
        { "title": "pyright run", "command": "stub.known" },
        { "title": "pyright organize", "kind": "source.organizeImports", "edit": edit },
        { "title": "pyright fix", "kind": "quickfix", "edit": edit },
    ]);
    let second = json!([
        { "title": "ruff fix", "kind": "quickfix", "edit": edit },
        { "title": "ruff extract", "kind": "refactor.extract", "edit": edit },
        { "title": "ruff preferred", "kind": "quickfix", "isPreferred": true, "edit": edit },
        {
            "title": "ruff fixes one",
            "kind": "quickfix",
            "diagnostics": [unused()],
            "edit": edit,
        },
        { "title": "ruff no kind", "edit": edit },
        { "title": "ruff run", "command": "stub.known" },
    ]);
    let answers = [
        (server("pyright"), offered_from(&server("pyright"), first)),
        (server("ruff"), offered_from(&server("ruff"), second)),
    ];

    assert_eq!(
        titles(&plugin.merged(&answers)),
        [
            "ruff fixes one",
            "ruff preferred",
            "pyright fix",
            "ruff fix",
            "ruff extract",
            "pyright organize",
            "pyright run",
            "ruff no kind",
            "ruff run",
        ]
    );
}

#[test]
fn one_server_s_actions_sort_by_kind_with_source_and_plain_refactors_tied() {
    let plugin = serving(&[("pyright", true)]);
    let edit = wire_edit("file:///w/a.py");
    let answer = json!([
        { "title": "no kind", "kind": "", "edit": edit },
        { "title": "organize", "kind": "source.organizeImports", "edit": edit },
        { "title": "refactor", "kind": "refactor", "edit": edit },
        { "title": "extract", "kind": "refactor.extract", "edit": edit },
        { "title": "fix", "kind": "quickfix", "edit": edit },
    ]);
    let answers = [(server("pyright"), offered_from(&server("pyright"), answer))];

    assert_eq!(
        titles(&plugin.merged(&answers)),
        ["fix", "extract", "organize", "refactor", "no kind"],
        "a tie keeps the order the server gave"
    );
}

#[test]
fn each_offer_is_kept_or_dropped_by_what_its_own_server_can_do() {
    let plugin = serving(&[("pyright", false), ("ruff", true)]);
    let action = json!([{
        "title": "Organize",
        "command": { "title": "Run", "command": "stub.known" },
    }]);
    let answers = [
        (server("pyright"), offered_from(&server("pyright"), action.clone())),
        (server("ruff"), offered_from(&server("ruff"), action)),
    ];

    let merged = plugin.merged(&answers);

    assert_eq!(merged.len(), 1, "pyright cannot run the command");
    assert_eq!(merged[0].server, server("ruff"));
}

#[test]
fn the_server_is_named_only_when_more_than_one_offered_something() {
    let action = json!([{ "title": "Organize", "edit": wire_edit("file:///w/a.py") }]);
    let mut offered = offered_from(&server("pyright"), action.clone());
    let alone: Vec<Option<String>> =
        choices(1, &offered).into_iter().map(|choice| choice.server).collect();
    offered.extend(offered_from(&server("ruff"), action));
    let together: Vec<Option<String>> =
        choices(1, &offered).into_iter().map(|choice| choice.server).collect();

    assert_eq!(alone, [None]);
    assert_eq!(together, [Some("pyright".into()), Some("ruff".into())]);
}

/// The server each resolved action says to run its command on.
#[derive(Default)]
struct Resolved(Mutex<Vec<ServerKey>>);

impl DispatchSink for Resolved {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        if let Some(resolution) = event.payload::<CodeActionResolved>() {
            self.0.lock().expect("not poisoned").push(resolution.server.clone());
        }
    }
}

#[test]
fn an_action_from_the_second_server_is_resolved_there() {
    let mut plugin = serving(&[("pyright", true), ("ruff", true)]);
    let mut to_first = plugin.servers.connect(server("pyright"));
    let mut to_second = plugin.servers.connect(server("ruff"));
    let action = json!([{ "title": "Extract", "kind": "refactor.extract", "data": 1 }]);
    let answers =
        [(server("pyright"), Vec::new()), (server("ruff"), offered_from(&server("ruff"), action))];
    let chosen = plugin.merged(&answers).pop().expect("offered");
    let resolved = Arc::new(Resolved::default());
    let dispatch = DispatchBus::new(resolved.clone());

    let origin = Origin { buffer_id: BUFFER, source_generation: 0, epoch: 0 };
    plugin.resolve_code_action(origin, chosen, &dispatch).expect("asked");

    assert!(sent(&mut to_first).is_empty(), "pyright offered nothing");
    let Some(Outbound::Request { method, reply, .. }) = sent(&mut to_second).pop() else {
        panic!("ruff was asked to resolve it");
    };
    assert_eq!(method, "codeAction/resolve");
    reply(Ok(
        json!({ "title": "Extract", "command": { "title": "Run", "command": "stub.known" } }),
    ));
    assert_eq!(*resolved.0.lock().expect("not poisoned"), [server("ruff")]);
}

#[test]
fn a_disabled_action_is_not_offered() {
    let result = json!([{
        "title": "Extract into function",
        "edit": wire_edit("file:///w/a.rs"),
        "disabled": { "reason": "Selection is not a valid expression" },
    }]);

    assert!(offered_from(&server("stub"), result).is_empty());
}

#[test]
fn an_action_whose_edit_would_change_nothing_is_not_offered() {
    let result = json!([
        { "title": "Does nothing", "edit": {} },
        { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
    ]);

    let titles: Vec<String> =
        offered_from(&server("stub"), result).into_iter().map(|offered| offered.title).collect();

    assert_eq!(titles, ["Import `HashMap`"], "an empty edit is not something to offer");
}

#[test]
fn an_action_naming_something_that_is_not_a_file_is_dropped() {
    let result = json!([
        { "title": "Somewhere else", "edit": wire_edit("untitled:scratch") },
        { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
    ]);

    let titles: Vec<String> =
        offered_from(&server("stub"), result).into_iter().map(|offered| offered.title).collect();

    assert_eq!(titles, ["Import `HashMap`"]);
}

#[test]
fn an_action_off_the_spec_is_dropped_and_the_rest_offered() {
    let result = json!([
        { "title": "Kind is a number", "kind": 7, "edit": wire_edit("file:///w/a.rs") },
        { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
    ]);

    let titles: Vec<String> =
        offered_from(&server("stub"), result).into_iter().map(|offered| offered.title).collect();

    assert_eq!(titles, ["Import `HashMap`"]);
}

#[test]
fn nothing_offered_is_not_a_failure() {
    assert!(offered_from(&server("stub"), Value::Null).is_empty());
    assert!(offered_from(&server("stub"), json!([])).is_empty());
}
