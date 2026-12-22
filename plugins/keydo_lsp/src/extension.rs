//! Methods a server adds to the protocol, such as Lean's `$/lean/plainGoal`: another plugin asks
//! them with [`AskServer`], hears the answer as [`ServerAnswered`], hears the notifications
//! this plugin does not act on itself as [`ServerNotified`], and hears a server come and go as
//! [`ServerStarted`] and [`ServerStopped`].

use std::collections::HashSet;
use std::path::PathBuf;

use keydo_core::action::Action;
use keydo_core::action::ActionParams;
use keydo_core::action::PluginTarget;
use keydo_core::buffer::BufferId;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::event::Event;
use keydo_core::register_action;
use keydo_core::window::WindowId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use snafu::Snafu;

use crate::DocumentRequest;
use crate::LspPlugin;
use crate::servers::Notice;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::wire::position;
use crate::wire::uri;

/// One question for a server, about one buffer: [`AskServer`]'s params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// The server's name in its [`ServerConfig`](crate::config::ServerConfig); only one attached
    /// to the buffer is asked.
    pub server: String,
    pub buffer_id: BufferId,
    pub method: String,
    /// A char offset in the buffer, sent as `position`.
    pub at: Option<usize>,
    /// The rest of the params; `textDocument`, and `position` with `at`, are added to them.
    pub params: Map<String, Value>,
    /// Names a line of questions: the window's next ask sent on it withdraws this one.
    pub channel: String,
}

impl ActionParams for Ask {}

pub struct AskServer;

impl Action for AskServer {
    const ID: &'static str = "keydo_lsp.ask_server";
    const TITLE: &'static str = "Ask Server";
    const DESCRIPTION: &'static str = "Ask a language server a method of its own.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = Ask;
    type Target = PluginTarget<LspPlugin>;
}

register_action!(AskServer, crate::LspPlugin::ask_server);

/// Why a question got no answer.
#[derive(Debug, Clone, PartialEq, Eq, Snafu)]
#[non_exhaustive]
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

/// A server answered a question asked with [`AskServer`], or could not be asked it; sent to the
/// window that asked.
pub struct ServerAnswered;

impl Event for ServerAnswered {
    type Payload = Answered;
    type Scope = InWindow;
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Answered {
    pub window_id: WindowId,
    pub channel: String,
    pub buffer_id: BufferId,
    /// The buffer's `mutation_epoch` the question was asked about.
    pub asked_at: u64,
    pub at: Option<usize>,
    pub result: Result<Value, AskFailed>,
}

impl Answered {
    pub fn new(
        window_id: WindowId,
        channel: impl Into<String>,
        buffer_id: BufferId,
        asked_at: u64,
        at: Option<usize>,
        result: Result<Value, AskFailed>,
    ) -> Self {
        Self { window_id, channel: channel.into(), buffer_id, asked_at, at, result }
    }
}

/// A server sent a notification outside the protocol, which this plugin does not act on.
pub struct ServerNotified;

impl Event for ServerNotified {
    type Payload = Notified;
    type Scope = Global;
}

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Notified {
    /// The server's name in its [`ServerConfig`](crate::config::ServerConfig).
    pub server: String,
    pub method: String,
    /// The file its `textDocument.uri` names, when it names one.
    pub path: Option<PathBuf>,
    pub params: Value,
}

impl Notified {
    /// A notification `server` sent; `path` is read from its `textDocument.uri`.
    pub fn new(server: impl Into<String>, method: impl Into<String>, params: Value) -> Self {
        let path = params["textDocument"]["uri"].as_str().and_then(uri::to_path);
        Self { server: server.into(), method: method.into(), path, params }
    }
}

/// A server that had started stopped running while files were open on it; what it said about them
/// no longer holds.
pub struct ServerStopped;

impl Event for ServerStopped {
    type Payload = Stopped;
    type Scope = Global;
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stopped {
    /// The server's name in its [`ServerConfig`](crate::config::ServerConfig).
    pub server: String,
    /// The buffers it was attached to.
    pub buffer_ids: Vec<BufferId>,
}

impl Stopped {
    pub fn new(server: impl Into<String>, buffer_ids: Vec<BufferId>) -> Self {
        Self { server: server.into(), buffer_ids }
    }
}

/// A server finished starting, a restart included, and can be asked about the files open on it.
pub struct ServerStarted;

impl Event for ServerStarted {
    type Payload = Started;
    type Scope = Global;
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Started {
    /// The server's name in its [`ServerConfig`](crate::config::ServerConfig).
    pub server: String,
    /// The buffers it is attached to.
    pub buffer_ids: Vec<BufferId>,
}

impl Started {
    pub fn new(server: impl Into<String>, buffer_ids: Vec<BufferId>) -> Self {
        Self { server: server.into(), buffer_ids }
    }
}

/// Buffers whose files one server forgets and is told of afresh, as Lean's "Restart File" does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reopen {
    /// The server's name in its [`ServerConfig`](crate::config::ServerConfig); buffers it is not
    /// attached to are left alone.
    pub server: String,
    pub buffer_ids: Vec<BufferId>,
}

impl ActionParams for Reopen {}

pub struct ReopenDocuments;

impl Action for ReopenDocuments {
    const ID: &'static str = "keydo_lsp.reopen_documents";
    const TITLE: &'static str = "Reopen Documents";
    const DESCRIPTION: &'static str = "Close and reopen buffers' files on a language server.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = Reopen;
    type Target = PluginTarget<LspPlugin>;
}

register_action!(ReopenDocuments, crate::LspPlugin::reopen_documents);

/// A server's answer to an [`AskServer`], on its way back to check it is still wanted.
pub(crate) struct AskResolved;

impl Event for AskResolved {
    type Payload = ResolvedAsk;
    type Scope = Global;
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
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        let asked_at =
            ctx.buffers().get(ask.buffer_id).map(|buffer| buffer.read().history().mutation_epoch());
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
            ctx.dispatch_event_here::<ServerAnswered>(Answered { result, ..answered });
        }
        Ok(())
    }

    /// Puts `ask` to its server, withdrawing the last question on its channel once this one is
    /// sent; `answered` arrives with the answer filled in.
    fn send_ask(
        &mut self,
        ask: &Ask,
        mut answered: Answered,
        ctx: &CtxMut<'_, InWindow>,
    ) -> Result<(), AskFailed> {
        let not_attached = || AskFailed::NotAttached { server: ask.server.clone() };
        let tracked = self.tracked.get(&ask.buffer_id).ok_or_else(not_attached)?;
        let server = tracked
            .servers
            .iter()
            .find(|attached| attached.name == ask.server)
            .cloned()
            .ok_or_else(not_attached)?;
        let buffer_arc = ctx.buffers().get(ask.buffer_id).ok_or_else(not_attached)?;
        let rope = buffer_arc.read().rope().clone();
        if !self.servers_hold(&tracked.path, &rope) {
            return Err(AskFailed::Behind);
        }
        let asking = (server.clone(), answered.window_id, ask.channel.clone());
        if let Some(previous) = self.in_flight_asks.remove(&asking) {
            self.servers.cancel(&server, previous.id);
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
        self.in_flight_asks.insert(asking, DocumentRequest { buffer_id: ask.buffer_id, id });
        Ok(())
    }

    pub(crate) fn reopen_documents(
        &mut self,
        reopen: &Reopen,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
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
            self.ask_when_settled(buffer_id, ctx.dispatch());
        }
        Ok(())
    }

    pub(crate) fn withdraw_asks(&mut self, asked: impl Fn(WindowId, BufferId) -> bool) {
        let withdrawn = self
            .in_flight_asks
            .extract_if(|(_, window, _), request| asked(*window, request.buffer_id));
        for ((server, _, _), request) in withdrawn {
            self.servers.cancel(&server, request.id);
        }
    }

    /// Passes an answer on, unless a newer question on its channel withdrew it.
    pub(crate) fn on_ask_resolved(
        &mut self,
        resolved: &ResolvedAsk,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let answered = &resolved.answered;
        let asking = (resolved.server.clone(), answered.window_id, answered.channel.clone());
        if self.in_flight_asks.get(&asking).map(|request| request.id) != Some(resolved.id) {
            return Ok(());
        }
        self.in_flight_asks.remove(&asking);
        ctx.dispatch().dispatch_event_in::<ServerAnswered>(answered.window_id, answered.clone());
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
    use keydo_core::buffer::events::BufferOpened;
    use keydo_core::transaction::Transaction;

    use super::*;
    use crate::servers::CapabilitiesLearned;
    use crate::servers::LearnedCapabilities;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::tests::notices;
    use crate::tests::sent;
    use crate::wire::capabilities::Capabilities;

    /// A plugin with `fake` attached to an open buffer holding `text`.
    fn serving(text: &str) -> Serving {
        let mut serving = Serving::new(text);
        serving.deliver::<BufferOpened>(serving.buffer_id());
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
            match event.into_payload::<ServerAnswered>() {
                Ok(answer) => answered.push(answer),
                Err(event) => serving.stage.deliver_event(&mut serving.plugged, event),
            }
        }
        let passed_on = serving.events();
        answered.extend(
            passed_on.into_iter().filter_map(|event| event.into_payload::<ServerAnswered>().ok()),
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
    async fn saving_as_withdraws_questions_about_the_previous_document() {
        let mut serving = serving("x\n");
        let ask = goal_at(&serving, 0);
        put(&mut serving, &ask);
        let Some(Outbound::Request { id, reply, .. }) = sent(&mut serving.received).pop() else {
            panic!("one request");
        };

        serving.save_as("other.rs");
        assert!(sent(&mut serving.received).iter().any(|message| {
            matches!(message, Outbound::Cancel { id: cancelled } if *cancelled == id)
        }));
        reply(Ok(json!("old")));
        assert!(answered(&mut serving).is_empty());
    }

    #[tokio::test]
    async fn a_question_in_flight_when_its_server_goes_is_answered_as_disconnected() {
        let mut serving = serving("x\n");
        let ask = goal_at(&serving, 0);
        put(&mut serving, &ask);
        let [Outbound::Request { reply, .. }] = &mut sent(&mut serving.received)[..] else {
            panic!("one request");
        };
        let reply = std::mem::replace(reply, Box::new(|_| {}));
        let buffer_id = serving.buffer_id();
        let server = serving.plugged.plugin().tracked[&buffer_id].servers[0].clone();

        serving.plugged.plugin().forget(&server);
        reply(Err(RequestFailed::Disconnected { method: "$/lean/plainGoal".into() }));

        let answered = answered(&mut serving);
        let [answer] = &answered[..] else { panic!("one answer: {answered:?}") };
        assert_eq!(answer.result, Err(AskFailed::Disconnected { server: "fake".into() }));
    }

    #[tokio::test]
    async fn a_question_about_an_edit_the_server_has_not_heard_leaves_the_last_one_asked() {
        let mut serving = serving("x\n");
        let earlier = goal_at(&serving, 0);
        put(&mut serving, &earlier);
        let [Outbound::Request { reply, .. }] = &mut sent(&mut serving.received)[..] else {
            panic!("one request");
        };
        let reply = std::mem::replace(reply, Box::new(|_| {}));
        let buffer = serving.stage.env().buffers().get_from_handle(serving.stage.buffer());
        {
            let mut buffer = buffer.write();
            let change = Transaction::change(buffer.rope(), [(0, 0, Some("y".into()))].into_iter());
            let (epoch, configured) =
                (buffer.history().mutation_epoch(), serving.stage.env().live_config().load());
            buffer.apply(change.changes(), epoch, configured.runtime.languages()).expect("applies");
        }

        let later = goal_at(&serving, 1);
        put(&mut serving, &later);
        reply(Ok(json!("earlier")));

        assert!(sent(&mut serving.received).is_empty(), "neither withdrawn nor asked");
        let results: Vec<_> =
            answered(&mut serving).into_iter().map(|answer| answer.result).collect();
        assert_eq!(results, [Err(AskFailed::Behind), Ok(json!("earlier"))]);
    }

    #[tokio::test]
    async fn a_server_finishing_its_handshake_is_heard_with_the_buffers_it_holds() {
        let mut serving = serving("x\n");
        let learned = LearnedCapabilities {
            server: serving.server.clone(),
            capabilities: Capabilities::default(),
        };

        serving.deliver::<CapabilitiesLearned>(learned);

        let started: Vec<Started> = serving
            .events()
            .into_iter()
            .filter_map(|event| event.into_payload::<ServerStarted>().ok())
            .collect();
        assert_eq!(started, [Started::new("fake", vec![serving.buffer_id()])]);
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

        let notified = Notified::new(server.name.clone(), "$/lean/fileProgress", params);

        assert_eq!(notified.path, Some(PathBuf::from("/w/a.lean")));
        assert_eq!(notified.server, "lean");
        assert_eq!(Notified::new(server.name, "$/x", json!({})).path, None);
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
