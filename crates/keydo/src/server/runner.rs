use std::any::TypeId;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRequest;
use keydo_core::action::WidgetDispatch;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferBuilder;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::events::ClosedBuffer;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::context::ExecutionContextFactory;
use keydo_core::context::ExecutionContextInner;
use keydo_core::context::RuntimeEnv;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::Event;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginDispatchError;
use keydo_core::server::ServerAction;
use keydo_core::term::TerminalEvent;
use keydo_core::term::TerminalInputEvent;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::KeyClaim;
use keydo_core::tui::widget::ViewEnv;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::ActiveWidget;
use keydo_core::window::KeyOutcome;
use keydo_core::window::PendingKeysSnapshot;
use keydo_core::window::Window;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowCommandError;
use keydo_core::window::WindowEventDispatchError;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOp;
use keydo_core::window::WindowOpened;
use keydo_server_common::BufferCellUpdate;
use keydo_server_common::ClientEvent;
use keydo_server_common::InitRequest;
use keydo_server_common::KeydoClientClient;
use keydo_server_common::RenderPayload;
use keydo_server_common::RenderResult;
use keydo_server_common::ServerResponse;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tarpc::tokio_util;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::oneshot;
use tokio_serde::formats::MessagePack;

use crate::server::workspace_cache::WorkspaceCache;

#[derive(Debug, Snafu)]
enum RunnerError {
    #[snafu(display("Unknown window id {window_id}"))]
    UnknownWindow {
        window_id: WindowId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Unknown action {action:?}"))]
    UnknownAction {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Missing dispatch for widget action {action:?}"))]
    MissingDispatch {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Widget action {action:?} invoked in wrong context (mode {mode:?}, widget {widget_type:?})"
    ))]
    WidgetActionWrongContext {
        action: ActionId,
        mode: ModeId,
        widget_type: TypeId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Widget action target widget {widget_id:?} is missing or not focusable for invocation {action:?}"
    ))]
    MissingWidgetForAction {
        action: ActionId,
        widget_id: WidgetId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Payload type mismatch for action {action:?}: expected {expected:?}, got {actual:?}"
    ))]
    PayloadTypeMismatch {
        action: ActionId,
        expected: TypeId,
        actual: TypeId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Inline key binding failed"))]
    InlineKeybinding {
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Plugin event handler failed"))]
    PluginEvent {
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Plugin dispatch failed"))]
    PluginDispatch {
        #[snafu(source(from(PluginDispatchError, Box::new)))]
        source: Box<PluginDispatchError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Widget event handler failed"))]
    WidgetEvent {
        #[snafu(source(from(WindowEventDispatchError, Box::new)))]
        source: Box<WindowEventDispatchError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Plugin action handler failed for action {action:?}"))]
    PluginAction {
        action: ActionId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Widget action handler failed for action {action:?}"))]
    WidgetAction {
        action: ActionId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Window command application failed"))]
    WindowCommands {
        #[snafu(source(from(WindowCommandError, Box::new)))]
        source: Box<WindowCommandError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to build buffer: {source}"))]
    BuildBuffer {
        #[snafu(source(from(BufferBuilderError, Box::new)))]
        source: Box<BufferBuilderError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to connect to callback socket {path:?}: {source:?}"))]
    ConnectClient {
        path: PathBuf,
        source: std::io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("RPC render request failed for window {window_id}: {source:?}"))]
    RenderRpc {
        window_id: WindowId,
        source: tarpc::client::RpcError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("RPC exit request failed for window {window_id}: {source:?}"))]
    ExitRpc {
        window_id: WindowId,
        source: tarpc::client::RpcError,
        #[snafu(implicit)]
        location: Location,
    },
}

pub enum ServerMsg {
    /// Initialize a new window and bootstrap the server-side state.
    Init {
        request: InitRequest,
        reply: oneshot::Sender<ServerResponse<WindowId>>,
    },
    /// Close a window
    CloseWindow {
        window_id: WindowId,
    },
    /// Client-side input or terminal events destined for a specific window.
    ClientEvent {
        window_id: WindowId,
        event: ClientEvent,
    },
    /// RPC-originated action request. Resolved and validated by the runner before dispatch.
    ///
    /// Kept separate from Dispatch to ensure action resolution happens server-side and to
    /// avoid requiring clients to construct ActionInvocation values.
    DispatchAction {
        window_id: WindowId,
        request: ActionRequest,
    },
    // /// Internal dispatch message produced by the dispatch bus once inputs are resolved.
    Dispatch {
        message: DispatchMessage,
    },
}

/// The runtime's windows, so a context can read any of them by id.
#[derive(Default)]
pub struct Windows(AHashMap<WindowId, WindowState>);

impl keydo_core::context::WindowLookup for Windows {
    fn window(&self, window_id: WindowId) -> Option<&keydo_core::window::Window> {
        self.0.get(&window_id).map(|state| &state.window)
    }
}

impl Windows {
    fn get(&self, window_id: &WindowId) -> Option<&WindowState> {
        self.0.get(window_id)
    }

    fn get_mut(&mut self, window_id: &WindowId) -> Option<&mut WindowState> {
        self.0.get_mut(window_id)
    }

    fn contains_key(&self, window_id: &WindowId) -> bool {
        self.0.contains_key(window_id)
    }

    fn insert(&mut self, window_id: WindowId, state: WindowState) {
        self.0.insert(window_id, state);
    }

    /// Takes a window out so it can be lent to a handler as `&mut` while the rest of the
    /// windows stay readable. Put it back with [`Windows::insert`].
    fn remove(&mut self, window_id: &WindowId) -> Option<WindowState> {
        self.0.remove(window_id)
    }

    fn ids(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.0.keys().copied()
    }
}

pub struct WindowState {
    pub window: Window,
    pub client: KeydoClientClient,
    pub last_buffer: Option<ratatui::buffer::Buffer>,
    pub active_claim: Option<KeyClaim>,
}

pub struct ServerRunner {
    env: RuntimeEnv,
    plugins: keydo_core::plugin::PluginRegistry,
    windows: Windows,
    dispatch_sink: Arc<dyn DispatchSink>,
    splash_factory: Option<crate::SplashFactory>,
    workspace_cache: WorkspaceCache,
    /// Windows a handler wrote into, drained into the repaint set each pass round the loop.
    written_to: HashSet<WindowId>,
}

impl ServerRunner {
    const MAX_BATCH: usize = 256;

    /// The standard path is [`crate::KeydoBuilder::build`], which validates
    /// that every plugin action has a loaded owner before constructing the
    /// [`PluginRegistry`] passed in here.
    pub fn new(
        env: RuntimeEnv,
        plugins: keydo_core::plugin::PluginRegistry,
        dispatch_sink: Arc<dyn DispatchSink>,
        splash_factory: Option<crate::SplashFactory>,
    ) -> Self {
        Self {
            env,
            plugins,
            windows: Windows::default(),
            written_to: HashSet::new(),
            dispatch_sink,
            splash_factory,
            workspace_cache: WorkspaceCache::new(),
        }
    }

    pub async fn run(mut self, mut rx: mpsc::UnboundedReceiver<ServerMsg>) {
        while let Some(first) = rx.recv().await {
            let mut batch = VecDeque::with_capacity(Self::MAX_BATCH);
            batch.push_back(first);

            let mut disconnected = false;
            while batch.len() < Self::MAX_BATCH {
                match rx.try_recv() {
                    Ok(msg) => batch.push_back(msg),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }

            let mut render_windows = HashSet::new();

            while let Some(msg) = batch.pop_front() {
                match msg {
                    ServerMsg::Init { request, reply } => {
                        let span = tracing::info_span!(
                            "server_init",
                            width = request.width,
                            height = request.height,
                            callback_socket = %request.callback_socket.display()
                        );
                        let _guard = span.enter();
                        let InitRequest {
                            width,
                            height,
                            callback_socket,
                            origin_window_id,
                            starting_action_requests,
                        } = request;
                        let response = match self
                            .handle_init(width, height, callback_socket, origin_window_id)
                            .await
                        {
                            Ok(window_id) => {
                                // Its first frame. Nothing else marks a window that has only
                                // just opened, and a client blocks until one arrives.
                                render_windows.insert(window_id);
                                for request in starting_action_requests {
                                    batch.push_back(ServerMsg::DispatchAction {
                                        window_id,
                                        request,
                                    });
                                }
                                ServerResponse::Ok(window_id)
                            }
                            Err(err) => {
                                tracing::error!("Init failed: {err}");
                                ServerResponse::Err(err.to_string())
                            }
                        };
                        let _ = reply.send(response);
                    }
                    ServerMsg::CloseWindow { window_id } => {
                        self.close_window(window_id);
                    }
                    ServerMsg::ClientEvent { window_id, event } => {
                        let span =
                            tracing::info_span!("server_client_event", window_id = window_id);
                        let _guard = span.enter();
                        if let Err(e) = self.handle_client_event(window_id, event) {
                            tracing::error!("Error handling client event {e:?}");
                        }
                        self.flush_buffer_edits_globally();
                        self.flush_closed_buffers_globally();
                        if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                    }
                    ServerMsg::DispatchAction { window_id, request } => {
                        let span =
                            tracing::info_span!("server_action_request", window_id = window_id);
                        let _guard = span.enter();
                        let response = self.handle_action_request(window_id, request).await;
                        self.flush_buffer_edits_globally();
                        self.flush_closed_buffers_globally();
                        let should_render = matches!(response, ServerResponse::Ok(()));
                        if !should_render && let ServerResponse::Err(err) = response {
                            tracing::warn!("Action request rejected: {err}");
                        }
                        if should_render && self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                    }
                    ServerMsg::Dispatch { message: DispatchMessage::Redraw } => {
                        render_windows.extend(self.windows.ids());
                    }
                    ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                        match event.addressed_to {
                            Some(window_id) => {
                                let span =
                                    tracing::info_span!("window_event", window_id = window_id);
                                let _guard = span.enter();
                                let dispatch = self.global_bus();
                                if let Err(err) = self.process_event(window_id, &event, &dispatch) {
                                    tracing::error!("Dispatch error for window {window_id}: {err}");
                                } else if self.windows.contains_key(&window_id) {
                                    render_windows.insert(window_id);
                                }
                            }
                            None => {
                                let span = tracing::info_span!("global_dispatch");
                                let _guard = span.enter();
                                if let Err(err) = self.handle_global_event(&event) {
                                    tracing::error!("Dispatch error: {err:#}");
                                }
                                // Any window could be showing what this was about.
                                render_windows.extend(self.windows.ids());
                            }
                        }
                        self.flush_buffer_edits_globally();
                        self.flush_closed_buffers_globally();
                    }
                    ServerMsg::Dispatch {
                        message: DispatchMessage::Action { window_id, invocation },
                    } => {
                        let span = tracing::info_span!("window_action", window_id = window_id);
                        let _guard = span.enter();
                        let dispatch = self.global_bus();
                        if let Err(err) =
                            self.run_action_invocation(window_id, &invocation, &dispatch)
                        {
                            tracing::error!("Dispatch error for window {window_id}: {err}");
                        } else if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                        self.flush_buffer_edits_globally();
                        self.flush_closed_buffers_globally();
                    }
                    ServerMsg::Dispatch {
                        message: DispatchMessage::ServerAction { window_id, action },
                    } => {
                        let span =
                            tracing::info_span!("window_server_action", window_id = window_id);
                        let _guard = span.enter();
                        if let Err(err) = self.handle_server_action(window_id, action).await {
                            tracing::error!("Dispatch error for window {window_id}: {err}");
                        } else if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                        self.flush_buffer_edits_globally();
                        self.flush_closed_buffers_globally();
                    }
                }
            }

            // Settled as well as repainted: a window written into from another window's
            // handler has had no settle pass of its own, and would be drawn unreconciled.
            let written_to: Vec<WindowId> = self.written_to.drain().collect();
            for window_id in written_to {
                if self.windows.contains_key(&window_id) {
                    self.settle_widgets(window_id);
                    render_windows.insert(window_id);
                }
            }

            for window_id in render_windows {
                if let Err(err) = self.push_render(window_id).await {
                    tracing::error!("Render error for window {window_id}: {err}");
                }
            }

            if disconnected {
                break;
            }
        }
    }

    async fn handle_init(
        &mut self,
        width: u16,
        height: u16,
        callback_socket: PathBuf,
        origin_window_id: Option<WindowId>,
    ) -> Result<WindowId, RunnerError> {
        let client = connect_client(callback_socket).await?;

        let origin_active_widget = match origin_window_id {
            Some(origin_id) => match self.windows.get(&origin_id) {
                Some(state) => Some(state.window.focused_widget()),
                None => {
                    tracing::warn!(
                        "Origin window {origin_id} missing while initializing new window"
                    );
                    None
                }
            },
            None => None,
        };

        let window = if let Some(splash_factory) = self.splash_factory.as_ref() {
            let main_widget = (splash_factory)();
            Window::new(
                width,
                height,
                main_widget,
                Arc::clone(&self.dispatch_sink),
                origin_window_id,
                origin_active_widget,
            )
        } else {
            let buffer =
                BufferBuilder::new().scratch("scratch").build().context(BuildBufferSnafu)?;
            let buffer_handle = self.env.buffers.insert(buffer);
            let buffer = self.env.buffers.get_from_handle(&buffer_handle);

            Window::new_with_active_buffer(
                width,
                height,
                buffer,
                buffer_handle,
                Arc::clone(&self.dispatch_sink),
                origin_window_id,
                origin_active_widget,
                &self.env.config,
            )
        };

        let window_id = window.id;
        self.windows.insert(
            window_id,
            WindowState { window, client, last_buffer: None, active_claim: None },
        );
        if let Err(err) = self.handle_global_event(&Event::new::<WindowOpened>(window_id)) {
            tracing::error!("Window opened handlers failed for window {window_id}: {err:#}");
        }

        Ok(window_id)
    }

    /// After each unit of work rather than per frame: an action may move a cursor and
    /// change the mode in either order, and only once it returns is the pair
    /// consistent enough to settle against.
    fn settle_widgets(&mut self, window_id: WindowId) {
        let Some(window_state) = self.windows.get_mut(&window_id) else { return };
        let workspace = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
        let env = ViewEnv { env: &self.env, workspace };
        window_state.window.settle_widgets(&env);
    }

    fn handle_client_event(
        &mut self,
        window_id: WindowId,
        event: ClientEvent,
    ) -> Result<(), RunnerError> {
        match event {
            ClientEvent::Term(term_event) => self.handle_term(window_id, term_event),
        }
    }

    async fn handle_action_request(
        &mut self,
        window_id: WindowId,
        request: ActionRequest,
    ) -> ServerResponse<()> {
        let invocation = match request.resolve(&self.env.actions) {
            Ok(invocation) => invocation,
            Err(err) => return self.reject_action_request(err.to_string()),
        };
        let Some(invocation) = invocation else {
            return self.reject_action_request(
                "Command line was empty (expected an action id)".to_string(),
            );
        };

        let dispatch = self.global_bus();
        match self.run_action_invocation(window_id, &invocation, &dispatch) {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err.to_string()),
        }
    }

    fn reject_action_request(&self, message: String) -> ServerResponse<()> {
        self.notify_error(format!("Action failed: {message}"));
        ServerResponse::Err(message)
    }

    /// Run an action invocation, surfacing failures to the user.
    fn run_action_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        // The window closed while this was in flight -- a server answer bouncing back into the
        // window that asked, say. The action was addressed to it and goes with it; there is
        // nobody left to tell, and `notify_error` would toast every other window.
        if !self.windows.contains_key(&window_id) {
            tracing::debug!(
                window_id,
                action = invocation.action.as_str(),
                "action dropped: window gone"
            );
            return Ok(());
        }
        let result = self.dispatch_invocation(window_id, invocation, dispatch);
        self.settle_widgets(window_id);
        if let Err(err) = result {
            self.notify_error(format!("Action failed: {err}"));
            return Err(err);
        }
        Ok(())
    }

    fn handle_term(
        &mut self,
        window_id: WindowId,
        term_event: CrosstermEvent,
    ) -> Result<(), RunnerError> {
        let dispatch = self.global_bus();
        if let CrosstermEvent::Resize(width, height) = term_event {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            window_state.window.width = width;
            window_state.window.height = height;
            self.process_event(
                window_id,
                &Event::new::<TerminalEvent>(TerminalInputEvent { window_id, input: term_event }),
                &dispatch,
            )?;
            return Ok(());
        }

        let chord = match term_event {
            CrosstermEvent::Key(k) => KeyChord::from_key_event(k),
            _ => None,
        };

        let Some(chord) = chord else {
            self.process_event(
                window_id,
                &Event::new::<TerminalEvent>(TerminalInputEvent { window_id, input: term_event }),
                &dispatch,
            )?;
            return Ok(());
        };

        if self.windows.get(&window_id).is_some_and(|w| w.active_claim.is_some()) {
            self.run_active_claim(window_id, chord, &dispatch)?;
            return Ok(());
        }

        let outcomes = {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            let active = window_state.window.focused_widget();
            let mode = active.mode;
            let counts = mode.counts();
            let trie = self.env.keymaps.build_trie_for_mode(active.widget_type, &mode);
            window_state.window.on_key(chord, term_event, &trie, mode, counts)
        };

        for outcome in outcomes {
            let result = match outcome {
                KeyOutcome::Replay(event) => self.process_event(
                    window_id,
                    &Event::new::<TerminalEvent>(TerminalInputEvent { window_id, input: event }),
                    &dispatch,
                ),
                KeyOutcome::Invoke { invocation, pending_keys } => {
                    self.with_keys_in_flight(window_id, pending_keys, |runner| {
                        runner.run_keybind(window_id, invocation, &dispatch)
                    })
                }
            };
            if let Err(err) = result {
                tracing::error!("Input outcome failed for window {window_id}: {err}");
            }
        }

        Ok(())
    }

    /// Runs `run` with `keys` reported as `window_id`'s pending keys. Resolving a binding
    /// empties the buffer and consumes the count, so for as long as what those keys fired
    /// is running, this is the only place they still exist.
    ///
    /// Puts back what it displaced rather than clearing, so the bracket holds without
    /// depending on nothing else being inside it. Looks the window up twice because `run`
    /// takes it out of the map and puts it back.
    fn with_keys_in_flight<R>(
        &mut self,
        window_id: WindowId,
        keys: PendingKeysSnapshot,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let displaced = self
            .windows
            .get_mut(&window_id)
            .and_then(|window_state| window_state.window.set_keys_in_flight(Some(keys)));
        let result = run(self);
        if let Some(window_state) = self.windows.get_mut(&window_id) {
            window_state.window.set_keys_in_flight(displaced);
        }
        result
    }

    fn run_keybind(
        &mut self,
        window_id: WindowId,
        invocation: BindingInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        match invocation {
            BindingInvocation::Action(invocation) => {
                self.run_action_invocation(window_id, &invocation, dispatch)
            }
            BindingInvocation::Inline(handler) => {
                let factory = ExecutionContextFactory::new(&self.env, dispatch, &self.windows);
                let window_state =
                    self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;
                let workspace_snapshot = self
                    .workspace_cache
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
                // Inline keybinds run against the full window (nothing detached).
                let (result, ops) =
                    factory.with_window(&window_state.window, &workspace_snapshot, |ctx| {
                        handler(ctx).context(InlineKeybindingSnafu)
                    });
                self.apply_queued_ops(ops).ok();
                result
            }
        }
    }

    fn process_event(
        &mut self,
        window_id: WindowId,
        event: &Event,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let result = self.deliver_event(window_id, event, dispatch);
        self.settle_widgets(window_id);
        result
    }

    fn deliver_event(
        &mut self,
        window_id: WindowId,
        event: &Event,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        self.update_workspace_cache_for_event(event);
        let window_state =
            self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;

        let plugin_workspace_snapshot = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
        // Plugin event handlers run against the full window (nothing detached).
        let factory = ExecutionContextFactory::new(&self.env, dispatch, &self.windows);
        let plugins = &mut self.plugins;
        let (plugin_event_result, ops) =
            factory.with_window(&window_state.window, &plugin_workspace_snapshot, |ctx| {
                for plugin in plugins.plugins_mut().iter_mut() {
                    if let Err(err) = plugin.handle_event(event.event_type, &*event.payload, ctx) {
                        match err {
                            PluginDispatchError::EventHandlerFailed { source, .. } => {
                                return Err(RunnerError::PluginEvent {
                                    source,
                                    location: location!(),
                                });
                            }
                            _ => {
                                tracing::error!("Plugin event dispatch failed: {err}");
                                return Err(RunnerError::PluginDispatch {
                                    source: Box::new(err),
                                    location: location!(),
                                });
                            }
                        }
                    }
                }
                Ok(())
            });
        self.apply_queued_ops(ops).ok();
        plugin_event_result?;

        let active_buffer_id = self
            .windows
            .get(&window_id)
            .context(UnknownWindowSnafu { window_id })?
            .window
            .active_buffer_id;

        let widget_workspace_snapshot =
            self.workspace_cache.snapshot_for_window(active_buffer_id, &self.env.buffers);
        // Held aside for the call: a widget is detached from this window while it runs, so the
        // window cannot also be lent out through the lookup.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let dispatched = window_state.window.dispatch_widget_event(
            event,
            &self.env,
            dispatch,
            &widget_workspace_snapshot,
            &self.windows,
        );
        let (dispatched, ops) = dispatched;
        self.windows.insert(window_id, window_state);
        self.apply_queued_ops(ops).ok();
        dispatched.context(WidgetEventSnafu)?;

        Ok(())
    }

    fn update_workspace_cache_for_event(&mut self, event: &Event) {
        let is_workspace_event = event.event_type == TypeId::of::<OpenedBuffer>()
            || event.event_type == TypeId::of::<SavedBuffer>();

        if !is_workspace_event {
            return;
        }

        let Some(buffer_id) = event.payload.downcast_ref::<BufferId>() else { return };
        self.workspace_cache.update_for_buffer_id(&self.env.buffers, *buffer_id);
    }

    fn resolve_dispatch_target(window: &Window, dispatch: WidgetDispatch) -> ActiveWidget {
        match dispatch {
            WidgetDispatch::Focused => window.focused_widget(),
            WidgetDispatch::Main => {
                let id = window.main_focus_id();
                window.active_widget(id)
            }
            WidgetDispatch::FocusStackMostRecent => window.focus_stack_most_recent(),
        }
    }

    fn dispatch_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        // Held aside for the call: a widget action detaches a widget from this window, so the
        // window cannot also be lent out through the lookup. Put back on every path.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let mut queued = Vec::new();
        let outcome = self.run_invocation(&mut window_state, invocation, dispatch, &mut queued);
        self.windows.insert(window_id, window_state);
        let applied = self.apply_queued_ops(queued).context(WindowCommandsSnafu);
        outcome.and(applied)
    }

    /// Runs `invocation` against a window the caller has taken out of the map, pushing what
    /// its handlers queued onto `queued`.
    ///
    /// Fills `queued` on the error path too: what a failing handler wrote before failing stands.
    fn run_invocation(
        &mut self,
        window_state: &mut WindowState,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
        queued: &mut Vec<(WindowId, WindowOp)>,
    ) -> Result<(), RunnerError> {
        let registered = self
            .env
            .actions
            .get(&invocation.action)
            .context(UnknownActionSnafu { action: invocation.action })?;

        let factory = ExecutionContextFactory::new(&self.env, dispatch, &self.windows);

        let payload = {
            let workspace_snapshot = self
                .workspace_cache
                .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
            // Param evaluation reads the full window (nothing detached).
            let (outcome, ops) =
                factory.with_window(&window_state.window, &workspace_snapshot, |ctx| {
                    invocation.params.evaluate(ctx)
                });
            // Queued during param evaluation; applied once the window is back in the map.
            queued.extend(ops);
            outcome
        };

        ensure!(
            payload.as_ref().type_id() == registered.params_type,
            PayloadTypeMismatchSnafu {
                action: invocation.action,
                expected: registered.params_type,
                actual: payload.as_ref().type_id(),
            }
        );

        match &registered.kind {
            keydo_core::action::ActionKind::Plugin { .. } => {
                let workspace_snapshot = self
                    .workspace_cache
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
                // Resolved before the context opens: nothing has been queued yet,
                // so failing here has nothing to apply.
                let plugin =
                    self.plugins.plugin_mut_for_action(invocation.action).ok_or_else(|| {
                        RunnerError::PluginAction {
                            action: invocation.action,
                            source: anyhow::anyhow!("No plugin registered for action"),
                            location: location!(),
                        }
                    })?;

                // Plugin action handlers run against the full window.
                let (handle_result, ops) =
                    factory.with_window(&window_state.window, &workspace_snapshot, |ctx| {
                        plugin.handle_action(&invocation.action, payload.as_ref(), ctx).map_err(
                            |err| match err {
                                PluginDispatchError::ActionHandlerFailed { source, .. } => {
                                    RunnerError::PluginAction {
                                        action: invocation.action,
                                        source,
                                        location: location!(),
                                    }
                                }
                                _ => {
                                    tracing::error!("Plugin action dispatch failed: {err}");
                                    RunnerError::PluginDispatch {
                                        source: Box::new(err),
                                        location: location!(),
                                    }
                                }
                            },
                        )
                    });
                queued.extend(ops);
                handle_result?;

                Ok(())
            }
            keydo_core::action::ActionKind::Widget { handler, bindings } => {
                let widget_dispatch = invocation
                    .dispatch
                    .context(MissingDispatchSnafu { action: invocation.action })?;
                let target = Self::resolve_dispatch_target(&window_state.window, widget_dispatch);

                ensure!(
                    bindings.iter().any(|ctx| {
                        ctx.widget_type == target.widget_type
                            && (ctx.mode.is_none() || ctx.mode == Some(target.mode))
                    }),
                    WidgetActionWrongContextSnafu {
                        action: invocation.action,
                        mode: target.mode,
                        widget_type: target.widget_type,
                    }
                );

                let workspace_snapshot = self
                    .workspace_cache
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
                let dispatched = factory.with_focus_widget(
                    &mut window_state.window,
                    target.id.widget_id(),
                    &workspace_snapshot,
                    |widget, ctx| (handler)(widget, target.id.widget_id(), payload.as_ref(), ctx),
                );
                let Some((result, ops)) = dispatched else {
                    return MissingWidgetForActionSnafu {
                        action: invocation.action,
                        widget_id: target.id.widget_id(),
                    }
                    .fail();
                };

                queued.extend(ops);
                let outcome = result.context(WidgetActionSnafu { action: invocation.action })?;

                Self::apply_action_outcome(window_state, outcome);

                Ok(())
            }
        }
    }

    fn apply_action_outcome(
        window_state: &mut WindowState,
        outcome: keydo_core::action::ErasedWidgetActionOutcome,
    ) {
        match outcome {
            keydo_core::action::ErasedWidgetActionOutcome::Done => {}
            keydo_core::action::ErasedWidgetActionOutcome::ClaimKeys(claim) => {
                window_state.active_claim = Some(claim);
            }
        }
    }

    fn run_active_claim(
        &mut self,
        window_id: WindowId,
        chord: KeyChord,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let result = self.deliver_active_claim(window_id, chord, dispatch);
        self.settle_widgets(window_id);
        result
    }

    fn deliver_active_claim(
        &mut self,
        window_id: WindowId,
        chord: KeyChord,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        // Held aside for the call: the claimed widget is detached while it runs, so this
        // window cannot also be lent out through the lookup.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let Some(mut claim) = window_state.active_claim.take() else {
            self.windows.insert(window_id, window_state);
            return Ok(());
        };

        let target = window_state.window.focused_widget();
        let workspace_snapshot = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
        let factory = ExecutionContextFactory::new(&self.env, dispatch, &self.windows);
        let dispatched = factory.with_focus_widget(
            &mut window_state.window,
            target.id.widget_id(),
            &workspace_snapshot,
            |widget, ctx| claim(widget, target.id.widget_id(), ctx, chord),
        );
        let Some((flow, ops)) = dispatched else {
            tracing::warn!(
                window_id,
                widget_id = target.id.widget_id(),
                "active claim dropped: focused widget vanished before the next key"
            );
            self.windows.insert(window_id, window_state);
            return Ok(());
        };

        if flow == Flow::Continue {
            window_state.active_claim = Some(claim);
        }
        self.windows.insert(window_id, window_state);
        self.apply_queued_ops(ops).context(WindowCommandsSnafu)?;

        Ok(())
    }

    /// Delivers an event that named no window: plugin handlers run once, every window's
    /// widgets see it.
    fn handle_global_event(&mut self, event: &Event) -> Result<(), RunnerError> {
        tracing::info!("Dispatching event: {}", event.event_name);
        self.update_workspace_cache_for_event(event);

        let bus = self.global_bus();
        let workspace = self.workspace_cache.snapshot_for_window(None, &self.env.buffers);
        let mut ctx = ExecutionContextInner::windowless(&self.env, &bus, &workspace, &self.windows);
        let mut failure = None;
        for plugin in self.plugins.plugins_mut().iter_mut() {
            if let Err(err) = plugin.handle_event(event.event_type, &*event.payload, &mut ctx) {
                match err {
                    PluginDispatchError::EventHandlerFailed { source, .. } => {
                        failure.get_or_insert(RunnerError::PluginEvent {
                            source,
                            location: location!(),
                        });
                    }
                    _ => {
                        tracing::error!("Plugin event dispatch failed: {err}");
                        failure.get_or_insert(RunnerError::PluginDispatch {
                            source: Box::new(err),
                            location: location!(),
                        });
                    }
                }
            }
        }

        // Writes a handler queued against a named window, now that nothing borrows the map.
        let queued = ctx.into_ops();
        self.apply_queued_ops(queued).ok();

        let window_ids: Vec<WindowId> = self.windows.ids().collect();
        for window_id in window_ids {
            let dispatch = self.global_bus();
            // Held aside for the call: the widget being dispatched to is detached from this
            // window, so the window cannot also be lent out through the lookup.
            let Some(mut window_state) = self.windows.remove(&window_id) else { continue };
            let snapshot = self
                .workspace_cache
                .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
            let dispatched = window_state.window.dispatch_widget_event(
                event,
                &self.env,
                &dispatch,
                &snapshot,
                &self.windows,
            );
            let (dispatched, ops) = dispatched;
            self.windows.insert(window_id, window_state);
            self.apply_queued_ops(ops).ok();
            if let Err(err) = dispatched {
                tracing::error!("Widget event dispatch failed in window {window_id}: {err}");
            }
            self.settle_widgets(window_id);
        }

        failure.map_or(Ok(()), Err)
    }

    /// Applies what a handler queued, grouped by the window each write is for. A window that
    /// closed while the handler ran takes its writes with it.
    ///
    /// Reports the first failure but applies every window's writes regardless: one window
    /// refusing an op is not a reason to drop another's.
    fn apply_queued_ops(
        &mut self,
        ops: Vec<(WindowId, WindowOp)>,
    ) -> Result<(), WindowCommandError> {
        if ops.is_empty() {
            return Ok(());
        }
        let dispatch = self.global_bus();
        let mut failure = None;
        for (window_id, ops) in group_by_window(ops) {
            let Some(window_state) = self.windows.get_mut(&window_id) else {
                tracing::debug!(window_id, "queued writes dropped: window gone");
                continue;
            };
            match window_state.window.apply_window_ops(
                ops,
                &self.env.buffers,
                &self.env.config,
                &dispatch,
            ) {
                Ok(()) => {}
                Err(err) => {
                    tracing::error!("Queued write failed for window {window_id}: {err:#}");
                    failure.get_or_insert(err);
                }
            }
            self.written_to.insert(window_id);
        }
        failure.map_or(Ok(()), Err)
    }

    fn global_bus(&self) -> DispatchBus {
        DispatchBus::new(self.dispatch_sink.clone())
    }

    /// Drops a window and announces it once; a window already removed is not announced again.
    fn close_window(&mut self, window_id: WindowId) {
        if self.windows.remove(&window_id).is_none() {
            return;
        }
        self.global_bus().dispatch_event::<WindowClosed>(window_id);
        self.flush_closed_buffers_globally();
    }

    /// Dispatch one `ClosedBuffer` per buffer the store has dropped since the last drain.
    fn flush_closed_buffers_globally(&self) {
        let bus = self.global_bus();
        for buffer_id in self.env.buffers.take_closed() {
            bus.dispatch_event::<ClosedBuffer>(buffer_id);
        }
    }

    /// Drain each buffer's edit outbox and dispatch one `EditedBuffer` per edit.
    fn flush_buffer_edits_globally(&self) {
        let bus = self.global_bus();
        for buffer in self.env.buffers.values() {
            for edit in buffer.write().take_pending_edits() {
                bus.dispatch_event::<EditedBuffer>(edit);
            }
        }
    }

    /// Every window shows notifications.
    fn notify(&self, notification: Notification) {
        self.global_bus().dispatch_event::<UserNotification>(notification);
    }

    fn notify_error(&self, message: impl Into<String>) {
        self.notify(Notification::error(message));
    }

    fn do_render(
        &mut self,
        window_id: WindowId,
    ) -> Result<(ratatui::buffer::Buffer, Option<keydo_core::window::CursorRenderInfo>), RunnerError>
    {
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let area = ratatui::layout::Rect {
            x: 0,
            y: 0,
            width: window_state.window.width,
            height: window_state.window.height,
        };
        let mut buffer = ratatui::buffer::Buffer::empty(area);

        let workspace = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.env.buffers);
        let view_env = ViewEnv { env: &self.env, workspace };
        let cursor = window_state.window.render(&view_env, &mut buffer, area);

        Ok((buffer, cursor))
    }

    async fn push_render(&mut self, window_id: WindowId) -> Result<(), RunnerError> {
        let (buffer, cursor) = self.do_render(window_id)?;
        let client = {
            let window_state =
                self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;
            window_state.client.clone()
        };

        let payload = {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            let payload = match window_state.last_buffer.as_ref() {
                Some(previous) if previous.area == buffer.area => {
                    let updates = previous
                        .diff(&buffer)
                        .into_iter()
                        .map(|(x, y, cell)| BufferCellUpdate { x, y, cell: cell.clone() })
                        .collect();
                    RenderPayload::Diff { area: buffer.area, updates }
                }
                _ => RenderPayload::Full { buffer: buffer.clone() },
            };
            window_state.last_buffer = Some(buffer);
            payload
        };

        let render = RenderResult { payload, cursor };
        client.render(context::current(), render).await.context(RenderRpcSnafu { window_id })?;
        Ok(())
    }

    async fn handle_server_action(
        &mut self,
        origin_window_id: WindowId,
        server_action: ServerAction,
    ) -> Result<(), RunnerError> {
        match server_action {
            ServerAction::CloseWindow { id: window_id } => {
                let client = self
                    .windows
                    .get(&window_id)
                    .context(UnknownWindowSnafu { window_id })?
                    .client
                    .clone();
                self.close_window(window_id);
                client.exit(context::current()).await.context(ExitRpcSnafu { window_id })?;
            }
            ServerAction::WriteTerminal(bytes) => {
                self.write_terminal(origin_window_id, bytes).await;
            }
        }
        Ok(())
    }

    /// Forward `bytes` to the terminal owned by `origin_window_id`'s client.
    ///
    /// Deliberately infallible: a terminal write is a side effect on top of whatever the user
    /// actually asked for, and failing the surrounding action because it did not land would be
    /// worse than dropping it. Terminals do not acknowledge these sequences either, so even
    /// success here only means the bytes left the process.
    async fn write_terminal(&mut self, origin_window_id: WindowId, bytes: Vec<u8>) {
        let Some(window_state) = self.windows.get(&origin_window_id) else {
            tracing::warn!(
                window_id = origin_window_id,
                "Terminal write addressed to a window that no longer exists"
            );
            return;
        };

        if let Err(err) = window_state.client.write_terminal(context::current(), bytes).await {
            tracing::error!(
                window_id = origin_window_id,
                "Failed to send a terminal write to the client: {err}"
            );
        }
    }
}

async fn connect_client(callback_socket: PathBuf) -> Result<KeydoClientClient, RunnerError> {
    let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
    let conn = UnixStream::connect(&callback_socket)
        .await
        .context(ConnectClientSnafu { path: callback_socket })?;
    let transport = serde_transport::new(codec_builder.new_framed(conn), MessagePack::default());
    Ok(KeydoClientClient::new(client::Config::default(), transport).spawn())
}

/// Groups queued writes by the window each is for, in the order the windows were first
/// written to -- so a handler that wrote into two of them gets them applied, and their events
/// dispatched, in that order.
///
/// A scan rather than a map: a handler writes into a window or two.
fn group_by_window(ops: Vec<(WindowId, WindowOp)>) -> Vec<(WindowId, Vec<WindowOp>)> {
    let mut by_window: Vec<(WindowId, Vec<WindowOp>)> = Vec::new();
    for (window_id, op) in ops {
        match by_window.iter_mut().find(|(id, _)| *id == window_id) {
            Some((_, queued)) => queued.push(op),
            None => by_window.push((window_id, vec![op])),
        }
    }
    by_window
}

pub struct RunnerDispatchSink {
    tx: mpsc::UnboundedSender<ServerMsg>,
}

impl RunnerDispatchSink {
    pub fn new(tx: mpsc::UnboundedSender<ServerMsg>) -> Self {
        Self { tx }
    }
}

impl DispatchSink for RunnerDispatchSink {
    fn dispatch(&self, message: DispatchMessage) {
        if self.tx.send(ServerMsg::Dispatch { message }).is_err() {
            tracing::error!("Failed to dispatch message; the run loop is gone");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::OnceLock;

    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;
    use keydo_core::action::ActionRegistryBuilder;
    use keydo_core::buffer::core::BufferBuilder;
    use keydo_core::buffer::store::BufferStore;
    use keydo_core::config::EditorConfig;
    use keydo_core::config::GlobalConfig;
    use keydo_core::config::ThemeConfig;
    use keydo_core::extensions::GlobalExtensions;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::keymap::KeymapTrie;
    use keydo_core::keymap::default_leader_sequence;
    use keydo_core::multiplexer::CommandTemplate;
    use keydo_core::multiplexer::MultiplexerConfig;
    use keydo_core::runtime::GlobalRuntime;
    use keydo_core::server::LoggingInfo;
    use keydo_core::server::ServerSnapshot;
    use keydo_core::tui::widget::document::decoration::GlobalDecorationRegistry;
    use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
    use keydo_core::tui::widget::editor::NoopEditorMovementFactory;
    use keydo_core::window::WindowOp;

    use super::*;

    /// Built once: `GlobalRuntime::new` reads the theme and language config from disk.
    fn test_env() -> RuntimeEnv {
        static CONFIG: OnceLock<(Arc<GlobalConfig>, Arc<GlobalRuntime>)> = OnceLock::new();
        let (config, runtime) = CONFIG.get_or_init(|| {
            let multiplexer = MultiplexerConfig::new(
                CommandTemplate { program: "true", args: &["{script}"] },
                CommandTemplate { program: "true", args: &["{script}"] },
            )
            .expect("test multiplexer config");
            let config = Arc::new(GlobalConfig {
                editor_movement: Arc::new(NoopEditorMovementFactory),
                editor: EditorConfig::default(),
                leader: default_leader_sequence(),
                multiplexer,
                theme: ThemeConfig::default(),
            });
            let runtime = Arc::new(GlobalRuntime::new(&config).expect("test runtime"));
            (config, runtime)
        });
        RuntimeEnv {
            buffers: Arc::new(BufferStore::default()),
            config: Arc::clone(config),
            runtime: Arc::clone(runtime),
            actions: Arc::new(ActionRegistryBuilder::new().finish().expect("action registry")),
            keymaps: Arc::new(KeymapRegistry::default()),
            gutters: Arc::new(GlobalGutterRegistry::default()),
            decorations: Arc::new(GlobalDecorationRegistry::default()),
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(
                0,
                LoggingInfo::new(PathBuf::new(), String::new()),
            ),
        }
    }

    /// A runner with no windows, and the channel its dispatches land on.
    fn test_runner() -> (ServerRunner, mpsc::UnboundedReceiver<ServerMsg>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let sink = Arc::new(RunnerDispatchSink::new(tx));
        let actions = ActionRegistryBuilder::new().finish().expect("action registry");
        let plugins =
            keydo_core::plugin::PluginRegistry::new(Vec::new(), &actions).expect("no plugins");
        let runner = ServerRunner::new(test_env(), plugins, sink, None);
        (runner, rx)
    }

    fn remove(widget_id: u64) -> WindowOp {
        WindowOp::RemoveWidget { widget_id }
    }

    #[test]
    fn writes_are_grouped_by_the_window_they_are_for() {
        let grouped = group_by_window(vec![(1, remove(10)), (2, remove(20)), (1, remove(11))]);

        assert_eq!(grouped.len(), 2, "two windows");
        assert_eq!(grouped[0].0, 1);
        assert_eq!(grouped[1].0, 2);
    }

    /// The order a handler wrote them in, so the events they dispatch arrive in that order
    /// rather than in whatever order a hash map happened to hold.
    #[test]
    fn a_window_keeps_the_order_its_writes_were_queued_in() {
        let grouped = group_by_window(vec![(1, remove(10)), (2, remove(20)), (1, remove(11))]);

        let first = &grouped[0].1;
        assert_eq!(first.len(), 2);
        assert!(matches!(first[0], WindowOp::RemoveWidget { widget_id: 10 }));
        assert!(matches!(first[1], WindowOp::RemoveWidget { widget_id: 11 }));
    }

    /// A server answer comes back into the window that asked. Close that window while the
    /// server is still thinking and the action lands on nothing -- which is not a failure
    /// anyone can act on, and `notify_error` would announce it to every window still open.
    #[test]
    fn an_action_for_a_window_that_has_closed_is_dropped_quietly() {
        let (mut runner, mut dispatched) = test_runner();
        let invocation = ActionInvocation {
            action: ActionId::new("test.absent"),
            params: keydo_core::keymap::ParamsSource::Unit,
            dispatch: None,
        };
        let bus = runner.global_bus();

        let outcome = runner.run_action_invocation(7, &invocation, &bus);

        assert!(outcome.is_ok(), "dropped, not failed: {outcome:?}");
        assert!(dispatched.try_recv().is_err(), "and nobody was told");
    }

    /// The window a handler wrote into can close before its writes are drained.
    #[test]
    fn queued_writes_for_a_window_that_has_closed_are_dropped() {
        let (mut runner, _dispatched) = test_runner();

        let applied = runner.apply_queued_ops(vec![(7, WindowOp::RemoveWidget { widget_id: 1 })]);

        assert!(applied.is_ok(), "a window that is gone is not a failure: {applied:?}");
        assert!(runner.written_to.is_empty(), "and nothing is marked for repaint");
    }

    /// A window in the map. `handle_init` needs a socket to answer over; this is the
    /// same state with an in-memory client, which nothing here renders to.
    fn open_window(runner: &mut ServerRunner) -> WindowId {
        let (transport, _server) = tarpc::transport::channel::unbounded();
        let client = KeydoClientClient::new(client::Config::default(), transport).spawn();
        let handle = runner
            .env
            .buffers
            .insert(BufferBuilder::new().scratch("scratch").build().expect("scratch buffer"));
        let buffer = runner.env.buffers.get_from_handle(&handle);
        let window = Window::new_with_active_buffer(
            80,
            24,
            buffer,
            handle,
            Arc::clone(&runner.dispatch_sink),
            None,
            None,
            &runner.env.config,
        );
        let window_id = window.id;
        runner.windows.insert(
            window_id,
            WindowState { window, client, last_buffer: None, active_claim: None },
        );
        window_id
    }

    /// A count typed but not yet resolved is live window state, so an action arriving
    /// while it is pending -- deferred over the bus, or from `kdc --action` -- reads it.
    /// Those two paths were handed an empty snapshot before. Neither was fired by those
    /// keys, but they are genuinely pending in the window, and the window is the answer.
    #[tokio::test]
    async fn an_action_arriving_mid_count_reads_what_is_pending() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let key = KeyEvent::new(KeyCode::Char('3'), KeyModifiers::empty());
        let window = &mut runner.windows.get_mut(&window_id).expect("open").window;

        let outcomes = window.on_key(
            KeyChord::from_key_event(key).expect("a chord"),
            CrosstermEvent::Key(key),
            &KeymapTrie::default(),
            ModeId::new("test.normal"),
            true,
        );

        assert!(outcomes.is_empty(), "a count alone fires nothing");
        assert_eq!(window.pending_keys().count, NonZeroUsize::new(3), "and stands until it does");
    }

    /// The keys that fired a keybind are what the window reports for as long as it runs,
    /// and are put back after. Running it is what takes the window out of the map, so the
    /// bracket has to survive that -- and has to close on the failing path too, or the
    /// status line is left showing the keys of something that already finished.
    #[tokio::test]
    async fn keys_that_fired_a_keybind_are_in_effect_until_it_returns() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let keys = PendingKeysSnapshot { keys: Vec::new(), count: NonZeroUsize::new(3) };

        let mut observed = None;
        let outcome: Result<(), ()> = runner.with_keys_in_flight(window_id, keys, |runner| {
            // Held aside for the call, exactly as `dispatch_invocation` does.
            let window_state = runner.windows.remove(&window_id).expect("open");
            observed = Some(window_state.window.pending_keys());
            runner.windows.insert(window_id, window_state);
            Err(())
        });

        assert!(outcome.is_err(), "the invocation failed");
        assert_eq!(observed.expect("it ran").count, NonZeroUsize::new(3), "and saw the count");
        assert!(
            runner.windows.get(&window_id).expect("open").window.pending_keys().is_empty(),
            "which went with it even so"
        );
    }

    #[test]
    fn nothing_queued_groups_to_nothing() {
        assert!(group_by_window(Vec::new()).is_empty());
    }
}
