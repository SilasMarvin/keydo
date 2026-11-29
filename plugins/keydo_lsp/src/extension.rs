//! Methods a server adds to the protocol, such as Lean's `$/lean/plainGoal`: another plugin asks
//! them with [`AskServer`], hears the answer as [`ServerAnswered`], and hears the notifications
//! this plugin does not act on itself as [`ServerNotified`].

use std::collections::HashSet;
use std::path::PathBuf;

use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionParams;
use keydo_core::action::ActionParamsHelp;
use keydo_core::action::KeydoAction;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::KeydoEvent;
use keydo_core::keymap::ParamsSource;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use snafu::Snafu;

use crate::LspPlugin;
use crate::servers::Notice;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::wire::position;
use crate::wire::uri;

/// One question for a server, about one buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// The server's name in `languages.toml`; only one attached to the buffer is asked.
    pub server: String,
    pub buffer_id: BufferId,
    pub method: String,
    /// A char offset in the buffer, sent as `position`.
    pub at: Option<usize>,
    /// The rest of the params; `textDocument`, and `position` with `at`, are added to them.
    pub params: Map<String, Value>,
    /// Names a line of questions: the window's next ask on it withdraws this one.
    pub channel: String,
}

impl ActionParams for Ask {
    fn parse(_argv: &[String]) -> anyhow::Result<Self> {
        Err(anyhow::anyhow!("asked by plugins with `keydo_lsp::extension::ask`, not typed"))
    }

    fn help() -> ActionParamsHelp {
        ActionParamsHelp { usage: "(asked by plugins)".into(), full: None }
    }
}

pub struct AskServer;

impl KeydoAction for AskServer {
    const ID: &'static str = "keydo_lsp.ask_server";
    const TITLE: &'static str = "Ask Server";
    const DESCRIPTION: &'static str = "Ask a language server a method of its own.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = Ask;
    type Target = PluginTarget<LspPlugin>;
}

register_action!(AskServer, crate::LspPlugin::ask_server);

/// Asks `ask` from `window_id`, whose [`ServerAnswered`] carries the answer.
pub fn ask(dispatch: &DispatchBus, window_id: WindowId, ask: Ask) {
    let invocation = ActionInvocation {
        action: ActionId::new(AskServer::ID),
        params: ParamsSource::static_value(ask),
        dispatch: None,
    };
    dispatch.dispatch_action_to(window_id, invocation);
}

/// Why a question got no answer.
#[derive(Debug, Clone, PartialEq, Eq, Snafu)]
pub enum AskFailed {
    #[snafu(display("{server} is not attached to this buffer"))]
    NotAttached { server: String },
    /// The buffer holds an edit the server has not been told of yet.
    #[snafu(display("the server has not been told of the latest edit"))]
    Behind,
    #[snafu(display("{server} refused {method}: {message}"))]
    Refused { server: String, method: String, code: i64, message: String },
    #[snafu(display("{server} went away before answering"))]
    Disconnected { server: String },
}

/// A server answered a question asked with [`AskServer`], or could not be asked it.
pub struct ServerAnswered;

impl KeydoEvent for ServerAnswered {
    type Payload = Answered;

    fn addressed_to(answered: &Answered) -> Option<WindowId> {
        Some(answered.window_id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answered {
    pub window_id: WindowId,
    pub channel: String,
    pub buffer_id: BufferId,
    /// The buffer's `mutation_epoch` the question was asked about.
    pub asked_at: u64,
    pub at: Option<usize>,
    pub result: Result<Value, AskFailed>,
}

/// A server sent a notification outside the protocol, which this plugin does not act on.
pub struct ServerNotified;

impl KeydoEvent for ServerNotified {
    type Payload = Notified;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notified {
    /// The server's name in `languages.toml`.
    pub server: String,
    pub method: String,
    /// The file its `textDocument.uri` names, when it names one.
    pub path: Option<PathBuf>,
    pub params: Value,
}

impl Notified {
    pub(crate) fn new(server: &ServerKey, method: &str, params: Value) -> Self {
        let path = params["textDocument"]["uri"].as_str().and_then(uri::to_path);
        Self { server: server.name.clone(), method: method.to_string(), path, params }
    }
}

/// Buffers whose files one server forgets and is told of afresh, as Lean's "Restart File" does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reopen {
    /// The server's name in `languages.toml`; buffers it is not attached to are left alone.
    pub server: String,
    pub buffer_ids: Vec<BufferId>,
}

impl ActionParams for Reopen {
    fn parse(_argv: &[String]) -> anyhow::Result<Self> {
        Err(anyhow::anyhow!("asked by plugins with `keydo_lsp::extension::reopen`, not typed"))
    }

    fn help() -> ActionParamsHelp {
        ActionParamsHelp { usage: "(asked by plugins)".into(), full: None }
    }
}

pub struct ReopenDocuments;

impl KeydoAction for ReopenDocuments {
    const ID: &'static str = "keydo_lsp.reopen_documents";
    const TITLE: &'static str = "Reopen Documents";
    const DESCRIPTION: &'static str = "Close and reopen buffers' files on a language server.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = Reopen;
    type Target = PluginTarget<LspPlugin>;
}

register_action!(ReopenDocuments, crate::LspPlugin::reopen_documents);

/// Asks for `reopen` from `window_id`.
pub fn reopen(dispatch: &DispatchBus, window_id: WindowId, reopen: Reopen) {
    let invocation = ActionInvocation {
        action: ActionId::new(ReopenDocuments::ID),
        params: ParamsSource::static_value(reopen),
        dispatch: None,
    };
    dispatch.dispatch_action_to(window_id, invocation);
}

/// A server's answer to an [`AskServer`], on its way back to check it is still wanted.
pub(crate) struct AskResolved;

impl KeydoEvent for AskResolved {
    type Payload = ResolvedAsk;
}

pub(crate) struct ResolvedAsk {
    pub server: ServerKey,
    pub id: i64,
    pub answered: Answered,
}

impl LspPlugin {
    pub(crate) fn ask_server(
        &mut self,
        ask: &Ask,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else {
            return Ok(PluginActionOutcome::Done);
        };
        let asked_at =
            ctx.buffers().get(ask.buffer_id).map(|buffer| buffer.read().history.mutation_epoch());
        let answered = Answered {
            window_id,
            channel: ask.channel.clone(),
            buffer_id: ask.buffer_id,
            asked_at: asked_at.unwrap_or_default(),
            at: ask.at,
            result: Ok(Value::Null),
        };
        if let Err(failed) = self.send_ask(ask, answered.clone(), ctx) {
            let result = Err(failed);
            ctx.dispatch().dispatch_event::<ServerAnswered>(Answered { result, ..answered });
        }
        Ok(PluginActionOutcome::Done)
    }

    /// Puts `ask` to its server, withdrawing the last question on its channel; `answered`
    /// arrives with the answer filled in.
    fn send_ask(
        &mut self,
        ask: &Ask,
        mut answered: Answered,
        ctx: &mut dyn ExecutionContext,
    ) -> Result<(), AskFailed> {
        let not_attached = || AskFailed::NotAttached { server: ask.server.clone() };
        let tracked = self.tracked.get(&ask.buffer_id).ok_or_else(not_attached)?;
        let server = tracked
            .servers
            .iter()
            .find(|attached| attached.name == ask.server)
            .cloned()
            .ok_or_else(not_attached)?;
        let asking = (server.clone(), answered.window_id, ask.channel.clone());
        if let Some(previous) = self.in_flight_asks.remove(&asking) {
            self.servers.cancel(&server, previous);
        }
        let buffer_arc = ctx.buffers().get(ask.buffer_id).ok_or_else(not_attached)?;
        let rope = buffer_arc.read().rope.clone();
        if !self.servers_hold(&tracked.path, &rope) {
            return Err(AskFailed::Behind);
        }
        let mut params = ask.params.clone();
        params.insert("textDocument".into(), json!(tracked.document()));
        if let Some(at) = ask.at {
            params.insert("position".into(), json!(position::char_to_position(rope.slice(..), at)));
        }

        let id = self.servers.next_request_id();
        let dispatch = ctx.dispatch().clone();
        let key = server.clone();
        self.servers.request_method(
            &server,
            id,
            ask.method.clone().into(),
            Value::Object(params),
            // Dispatched even on failure, so the request stops counting as in flight.
            Box::new(move |answer| {
                answered.result = answer.map_err(|failed| failed_ask(&key, failed));
                dispatch.dispatch_event::<AskResolved>(ResolvedAsk { server: key, id, answered });
            }),
        );
        self.in_flight_asks.insert(asking, id);
        Ok(())
    }

    pub(crate) fn reopen_documents(
        &mut self,
        reopen: &Reopen,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let mut reopened = HashSet::new();
        for buffer_id in &reopen.buffer_ids {
            let Some(tracked) = self.tracked.get(buffer_id) else { continue };
            let Some(server) =
                tracked.servers.iter().find(|attached| attached.name == reopen.server)
            else {
                continue;
            };
            let Some(held) = self.sent.get(&tracked.path) else { continue };
            if !reopened.insert(tracked.path.clone()) {
                continue;
            }
            tracing::debug!(server = %server.name, path = %tracked.path.display(), "reopening");
            self.servers.notify(server, Notice::DidClose { uri: tracked.uri.clone() });
            let opened = Notice::DidOpen {
                uri: tracked.uri.clone(),
                language_id: tracked.language_id.clone(),
                version: held.version,
                text: held.text.clone(),
            };
            self.servers.notify(server, opened);
        }
        let buffer_ids: Vec<BufferId> =
            reopened.iter().flat_map(|path| self.buffers_for_path(path)).collect();
        for buffer_id in buffer_ids {
            self.forget_tokens(buffer_id);
            self.ask_when_settled(buffer_id, ctx);
        }
        Ok(PluginActionOutcome::Done)
    }

    /// Withdraws every question a closing window asked.
    pub(crate) fn withdraw_asks(&mut self, window_id: WindowId) {
        let asked: Vec<_> =
            self.in_flight_asks.extract_if(|(_, asked_by, _), _| *asked_by == window_id).collect();
        for ((server, _, _), id) in asked {
            self.servers.cancel(&server, id);
        }
    }

    /// Passes an answer on, unless a newer question on its channel withdrew it.
    pub(crate) fn on_ask_resolved(
        &mut self,
        resolved: &ResolvedAsk,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let answered = &resolved.answered;
        let asking = (resolved.server.clone(), answered.window_id, answered.channel.clone());
        if self.in_flight_asks.get(&asking) != Some(&resolved.id) {
            return Ok(());
        }
        self.in_flight_asks.remove(&asking);
        ctx.dispatch().dispatch_event::<ServerAnswered>(answered.clone());
        Ok(())
    }
}

fn failed_ask(server: &ServerKey, failed: RequestFailed) -> AskFailed {
    let server = server.name.clone();
    match failed {
        RequestFailed::Server { method, code, message } => {
            AskFailed::Refused { server, method: method.into_owned(), code, message }
        }
        RequestFailed::Disconnected { .. } | RequestFailed::Cancelled => {
            AskFailed::Disconnected { server }
        }
    }
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::events::OpenedBuffer;
    use keydo_core::event::Event;
    use serde_json::json;

    use super::*;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::tests::notices;
    use crate::tests::sent;

    /// A plugin with `fake` attached to an open buffer holding `text`.
    fn serving(text: &str) -> Serving {
        let mut serving = Serving::new(text);
        serving.deliver::<OpenedBuffer>(serving.buffer_id());
        let _opened = sent(&mut serving.received);
        serving
    }

    fn goal_at(serving: &Serving, at: usize) -> Ask {
        Ask {
            server: "fake".into(),
            buffer_id: serving.buffer_id(),
            method: "$/lean/plainGoal".into(),
            at: Some(at),
            params: Map::new(),
            channel: "goal".into(),
        }
    }

    fn put(serving: &mut Serving, ask: &Ask) {
        let plugin = serving.plugged.plugin();
        serving.stage.handle(|ctx| plugin.ask_server(ask, ctx)).expect("asked");
    }

    /// The answers passed on so far, after handing the plugin the replies it was waiting on.
    fn answered(serving: &mut Serving) -> Vec<Answered> {
        let mut answered = Vec::new();
        for event in serving.events() {
            match event.payload.downcast_ref::<Answered>() {
                Some(answer) => answered.push(answer.clone()),
                None => serving.stage.deliver_event(&mut serving.plugged, event),
            }
        }
        let passed_on = serving.events();
        answered.extend(
            passed_on
                .iter()
                .filter_map(|event: &Event| event.payload.downcast_ref::<Answered>().cloned()),
        );
        answered
    }

    #[tokio::test]
    async fn a_question_names_the_document_and_the_position_and_keeps_its_own_params() {
        let mut serving = serving("theorem t : True := by\n  trivial\n");
        let mut ask = goal_at(&serving, 25);
        ask.params.insert("extra".into(), json!(1));

        put(&mut serving, &ask);

        let [Outbound::Request { method, params, .. }] = &sent(&mut serving.received)[..] else {
            panic!("one request");
        };
        assert_eq!(method, "$/lean/plainGoal");
        assert_eq!(params["position"], json!({ "line": 1, "character": 2 }));
        assert!(params["textDocument"]["uri"].as_str().is_some_and(|uri| uri.ends_with("main.rs")));
        assert_eq!(params["extra"], 1);
    }

    #[tokio::test]
    async fn the_next_question_on_a_channel_withdraws_the_last_and_drops_its_answer() {
        let mut serving = serving("x\n");
        let (earlier, later) = (goal_at(&serving, 0), goal_at(&serving, 1));
        put(&mut serving, &earlier);
        put(&mut serving, &later);

        let mut replies = Vec::new();
        let mut cancelled = Vec::new();
        for outbound in sent(&mut serving.received) {
            match outbound {
                Outbound::Request { id, reply, .. } => replies.push((id, reply)),
                Outbound::Cancel { id } => cancelled.push(id),
                _ => {}
            }
        }
        let [(first, first_reply), (_, second_reply)] =
            <[_; 2]>::try_from(replies).ok().expect("two asked");
        assert_eq!(cancelled, [first]);
        first_reply(Ok(json!("old")));
        second_reply(Ok(json!("new")));

        let answered = answered(&mut serving);
        let [answer] = &answered[..] else { panic!("one answer passed on: {answered:?}") };
        assert_eq!(answer.result, Ok(json!("new")));
        assert_eq!(answer.at, Some(1));
        assert_eq!(answer.channel, "goal");
    }

    #[tokio::test]
    async fn a_server_not_attached_to_the_buffer_is_answered_for_at_once() {
        let mut serving = serving("x\n");
        let ask = Ask { server: "lean".into(), ..goal_at(&serving, 0) };

        put(&mut serving, &ask);

        assert!(sent(&mut serving.received).is_empty(), "nobody asked");
        let answered = answered(&mut serving);
        let [answer] = &answered[..] else { panic!("one answer") };
        assert_eq!(answer.result, Err(AskFailed::NotAttached { server: "lean".into() }));
    }

    #[test]
    fn a_notification_names_the_file_its_document_is() {
        let server = crate::tests::key("lean");
        let params = json!({ "textDocument": { "uri": "file:///w/a.lean", "version": 3 } });

        let notified = Notified::new(&server, "$/lean/fileProgress", params);

        assert_eq!(notified.path, Some(PathBuf::from("/w/a.lean")));
        assert_eq!(notified.server, "lean");
        assert_eq!(Notified::new(&server, "$/x", json!({})).path, None);
    }

    #[tokio::test]
    async fn a_reopened_buffer_is_closed_and_opened_again_at_what_the_server_holds() {
        let mut serving = serving("theorem t : True := by\n  trivial\n");
        let reopen =
            |server: &str| Reopen { server: server.into(), buffer_ids: vec![serving.buffer_id()] };
        let (theirs, ours) = (reopen("lean"), reopen("fake"));
        let plugin = serving.plugged.plugin();

        serving.stage.handle(|ctx| plugin.reopen_documents(&theirs, ctx)).expect("reopened");
        assert!(sent(&mut serving.received).is_empty(), "lean is not attached");

        serving.stage.handle(|ctx| plugin.reopen_documents(&ours, ctx)).expect("reopened");
        let [Notice::DidClose { uri: closed }, Notice::DidOpen { uri: opened, text, .. }] =
            &notices(&mut serving.received)[..]
        else {
            panic!("a close and an open");
        };
        assert_eq!(closed, opened);
        assert_eq!(text.to_string(), "theorem t : True := by\n  trivial\n");
    }
}
