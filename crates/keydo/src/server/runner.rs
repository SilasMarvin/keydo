use std::any::TypeId;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRegistry;
use keydo_core::action::ActionRequest;
use keydo_core::action::WidgetDispatch;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferBuilder;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::buffer::store::BufferStore;
use keydo_core::config::GlobalConfig;
use keydo_core::context::ExecutionContextInner;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::Event;
use keydo_core::extensions::GlobalExtensions;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::PendingKeysSnapshot;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginDispatchError;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::server::ServerAction;
use keydo_core::server::ServerSnapshot;
use keydo_core::term::TerminalEvent;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::KeyClaim;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::decoration::GlobalDecorationRegistry;
use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
use keydo_core::window::ActiveWidget;
use keydo_core::window::Window;
use keydo_core::window::WindowCommandError;
use keydo_core::window::WindowEventDispatchError;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_server_common::BufferCellUpdate;
use keydo_server_common::ClientEvent;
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

use crate::server::pending_keys::KeyOutcome;
use crate::server::pending_keys::PendingKeys;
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
        "Widget action target widget {widget_id:?} not found for invocation {action:?}"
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
        width: u16,
        height: u16,
        callback_socket: PathBuf,
        origin_window_id: Option<WindowId>,
        starting_action_requests: Vec<ActionRequest>,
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
        window_id: WindowId,
        message: DispatchMessage,
    },
}

pub struct WindowState {
    pub window: Window,
    pub pending_keys: PendingKeys,
    pub client: KeydoClientClient,
    pub last_buffer: Option<ratatui::buffer::Buffer>,
    pub active_claim: Option<KeyClaim>,
}

pub struct ServerRunner {
    buffers: Arc<BufferStore>,
    plugins: keydo_core::plugin::PluginRegistry,
    config: Arc<GlobalConfig>,
    actions: Arc<ActionRegistry>,
    keymaps: Arc<KeymapRegistry>,
    server_snapshot: ServerSnapshot,
    windows: AHashMap<WindowId, WindowState>,
    dispatch_sink: Arc<dyn DispatchSink>,
    runtime: Arc<GlobalRuntime>,
    splash_factory: Option<crate::SplashFactory>,
    workspace_cache: WorkspaceCache,
    gutters: Arc<GlobalGutterRegistry>,
    decorations: Arc<GlobalDecorationRegistry>,
    globals: GlobalExtensions,
}

impl ServerRunner {
    const MAX_BATCH: usize = 256;

    /// The standard path is [`crate::KeydoBuilder::build`], which validates
    /// that every plugin action has a loaded owner before constructing the
    /// [`PluginRegistry`] passed in here.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plugins: keydo_core::plugin::PluginRegistry,
        config: Arc<GlobalConfig>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
        server_snapshot: ServerSnapshot,
        dispatch_sink: Arc<dyn DispatchSink>,
        runtime: Arc<GlobalRuntime>,
        splash_factory: Option<crate::SplashFactory>,
        gutters: Arc<GlobalGutterRegistry>,
        decorations: Arc<GlobalDecorationRegistry>,
    ) -> Self {
        Self {
            buffers: Arc::new(BufferStore::default()),
            plugins,
            config,
            actions,
            keymaps,
            server_snapshot,
            windows: AHashMap::new(),
            dispatch_sink,
            runtime,
            splash_factory,
            workspace_cache: WorkspaceCache::new(),
            gutters,
            decorations,
            globals: GlobalExtensions::new(),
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
                    ServerMsg::Init {
                        width,
                        height,
                        callback_socket,
                        origin_window_id,
                        starting_action_requests,
                        reply,
                    } => {
                        let span = tracing::info_span!(
                            "server_init",
                            width = width,
                            height = height,
                            callback_socket = %callback_socket.display()
                        );
                        let _guard = span.enter();
                        let response = match self
                            .handle_init(width, height, callback_socket, origin_window_id)
                            .await
                        {
                            Ok(window_id) => {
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
                        self.windows.remove(&window_id);
                    }
                    ServerMsg::ClientEvent { window_id, event } => {
                        let span =
                            tracing::info_span!("server_client_event", window_id = window_id);
                        let _guard = span.enter();
                        if let Err(e) = self.handle_client_event(window_id, event) {
                            tracing::error!("Error handling client event {e:?}");
                        }
                        self.flush_buffer_edits(window_id);
                        if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                    }
                    ServerMsg::DispatchAction { window_id, request } => {
                        let span =
                            tracing::info_span!("server_action_request", window_id = window_id);
                        let _guard = span.enter();
                        let response = self.handle_action_request(window_id, request).await;
                        self.flush_buffer_edits(window_id);
                        let should_render = matches!(response, ServerResponse::Ok(()));
                        if !should_render && let ServerResponse::Err(err) = response {
                            tracing::warn!("Action request rejected: {err}");
                        }
                        if should_render && self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                    }
                    ServerMsg::Dispatch { window_id, message } => {
                        let span = tracing::info_span!("server_dispatch", window_id = window_id);
                        let _guard = span.enter();
                        if let Err(err) = self.handle_dispatch(window_id, message).await {
                            tracing::error!("Dispatch error for window {window_id}: {err}");
                        } else if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                        self.flush_buffer_edits(window_id);
                    }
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
            let buffer_handle = self.buffers.insert(buffer);
            let buffer = self.buffers.get_from_handle(&buffer_handle);

            Window::new_with_active_buffer(
                width,
                height,
                buffer,
                buffer_handle,
                Arc::clone(&self.dispatch_sink),
                origin_window_id,
                origin_active_widget,
                &self.config,
            )
        };

        let window_id = window.id;
        self.windows.insert(
            window_id,
            WindowState {
                window,
                pending_keys: PendingKeys::default(),
                client,
                last_buffer: None,
                active_claim: None,
            },
        );
        self.dispatch_bus(window_id).dispatch_event::<WindowOpened>(window_id);

        Ok(window_id)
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
        let invocation = match request.resolve(&self.actions) {
            Ok(invocation) => invocation,
            Err(err) => return self.reject_action_request(window_id, err.to_string()),
        };
        let Some(invocation) = invocation else {
            return self.reject_action_request(
                window_id,
                "Command line was empty (expected an action id)".to_string(),
            );
        };

        match self.handle_dispatch(window_id, DispatchMessage::Action(invocation)).await {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err.to_string()),
        }
    }

    fn reject_action_request(&self, window_id: WindowId, message: String) -> ServerResponse<()> {
        self.notify_error(window_id, format!("Action failed: {message}"));
        ServerResponse::Err(message)
    }

    async fn handle_dispatch(
        &mut self,
        window_id: WindowId,
        message: DispatchMessage,
    ) -> Result<(), RunnerError> {
        let dispatch = self.dispatch_bus(window_id);
        match message {
            DispatchMessage::Event(event) => {
                tracing::info!("Dispatching event for window {window_id}: {}", event.event_name);
                self.process_event(window_id, &event, &dispatch)?;
            }
            DispatchMessage::Action(invocation) => {
                tracing::info!(
                    "Dispatching action for window {window_id}: {}",
                    invocation.action.as_str()
                );
                self.run_action_invocation(
                    window_id,
                    &invocation,
                    PendingKeysSnapshot::default(),
                    &dispatch,
                )?;
            }
            DispatchMessage::ServerAction(server_action) => {
                tracing::info!(
                    "Dispatching server action for window {window_id}: {server_action:?}"
                );
                self.handle_server_action(window_id, server_action).await?;
            }
        }

        Ok(())
    }

    /// Run an action invocation, surfacing failures to the user.
    fn run_action_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        pending_keys: PendingKeysSnapshot,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        if let Err(err) = self.dispatch_invocation(window_id, invocation, pending_keys, dispatch) {
            self.notify_error(window_id, format!("Action failed: {err}"));
            return Err(err);
        }
        Ok(())
    }

    fn handle_term(
        &mut self,
        window_id: WindowId,
        term_event: CrosstermEvent,
    ) -> Result<(), RunnerError> {
        let dispatch = self.dispatch_bus(window_id);
        if let CrosstermEvent::Resize(width, height) = term_event {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            window_state.window.width = width;
            window_state.window.height = height;
            self.process_event(window_id, &Event::new::<TerminalEvent>(term_event), &dispatch)?;
            return Ok(());
        }

        let chord = match term_event {
            CrosstermEvent::Key(k) => KeyChord::from_key_event(k),
            _ => None,
        };

        let Some(chord) = chord else {
            self.process_event(window_id, &Event::new::<TerminalEvent>(term_event), &dispatch)?;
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
            let trie = self.keymaps.build_trie_for_mode(active.widget_type, &mode);
            window_state.pending_keys.on_key(chord, term_event, &trie, mode, counts)
        };

        for outcome in outcomes {
            let result = match outcome {
                KeyOutcome::Replay(event) => {
                    self.process_event(window_id, &Event::new::<TerminalEvent>(event), &dispatch)
                }
                KeyOutcome::Invoke { invocation, pending_keys } => {
                    self.run_keybind(window_id, invocation, pending_keys, &dispatch)
                }
            };
            if let Err(err) = result {
                tracing::error!("Input outcome failed for window {window_id}: {err}");
            }
        }

        Ok(())
    }

    fn run_keybind(
        &mut self,
        window_id: WindowId,
        invocation: BindingInvocation,
        pending_keys: PendingKeysSnapshot,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        match invocation {
            BindingInvocation::Action(invocation) => {
                self.run_action_invocation(window_id, &invocation, pending_keys, dispatch)
            }
            BindingInvocation::Inline(handler) => {
                let window_state =
                    self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
                let workspace_snapshot = self
                    .workspace_cache
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
                let state =
                    keydo_core::window::WindowState::capture(&window_state.window, pending_keys);
                let mut keybind_ctx = ExecutionContextInner::new(
                    state,
                    Arc::clone(&self.buffers),
                    Arc::clone(&self.config),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                    workspace_snapshot,
                    Arc::clone(&self.keymaps),
                    self.globals.clone(),
                );
                let result = handler(&mut keybind_ctx).context(InlineKeybindingSnafu);
                if result.is_ok() {
                    keybind_ctx.drain(&mut window_state.window).context(WindowCommandsSnafu)?;
                }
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
        self.update_workspace_cache_for_event(event);
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let plugin_workspace_snapshot = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
        let plugin_state = keydo_core::window::WindowState::capture(
            &window_state.window,
            window_state.pending_keys.snapshot(),
        );
        let mut plugin_ctx = ExecutionContextInner::new(
            plugin_state,
            Arc::clone(&self.buffers),
            Arc::clone(&self.config),
            Arc::clone(&self.runtime),
            dispatch.clone(),
            self.actions.as_ref(),
            self.server_snapshot.clone(),
            plugin_workspace_snapshot,
            Arc::clone(&self.keymaps),
            self.globals.clone(),
        );
        let plugin_event_result: Result<(), _> = (|| {
            for plugin in self.plugins.plugins_mut().iter_mut() {
                if let Err(err) =
                    plugin.handle_event(event.event_type, &*event.payload, &mut plugin_ctx)
                {
                    match err {
                        PluginDispatchError::EventHandlerFailed { source, .. } => {
                            return Err(RunnerError::PluginEvent { source, location: location!() });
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
        })();
        // Drain queued ops from plugin event handlers.
        if let Err(err) = plugin_ctx.drain(&mut window_state.window) {
            tracing::error!("Plugin event drain failed: {err:#}");
        }
        plugin_event_result?;

        let widget_workspace_snapshot = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
        window_state
            .window
            .dispatch_widget_event(
                event,
                &self.buffers,
                Arc::clone(&self.config),
                Arc::clone(&self.runtime),
                dispatch,
                self.actions.as_ref(),
                self.server_snapshot.clone(),
                widget_workspace_snapshot,
                Arc::clone(&self.keymaps),
                self.globals.clone(),
            )
            .context(WidgetEventSnafu)?;

        Ok(())
    }

    fn update_workspace_cache_for_event(&mut self, event: &Event) {
        let is_workspace_event = event.event_type == TypeId::of::<OpenedBuffer>()
            || event.event_type == TypeId::of::<SavedBuffer>();

        if !is_workspace_event {
            return;
        }

        let Some(buffer_id) = event.payload.downcast_ref::<BufferId>() else { return };
        self.workspace_cache.update_for_buffer_id(&self.buffers, *buffer_id);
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
        pending_keys: PendingKeysSnapshot,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let registered = self
            .actions
            .get(&invocation.action)
            .context(UnknownActionSnafu { action: invocation.action })?;

        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let payload = {
            let workspace_snapshot = self
                .workspace_cache
                .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
            let state = keydo_core::window::WindowState::capture(
                &window_state.window,
                pending_keys.clone(),
            );
            let mut keybind_ctx = ExecutionContextInner::new(
                state,
                self.buffers.clone(),
                Arc::clone(&self.config),
                Arc::clone(&self.runtime),
                dispatch.clone(),
                self.actions.as_ref(),
                self.server_snapshot.clone(),
                workspace_snapshot,
                Arc::clone(&self.keymaps),
                self.globals.clone(),
            );
            let outcome = invocation.params.evaluate(&mut keybind_ctx);
            // Drain any ops queued during param evaluation.
            keybind_ctx.drain(&mut window_state.window).ok();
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
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
                let action_state =
                    keydo_core::window::WindowState::capture(&window_state.window, pending_keys);

                let mut plugin_ctx = ExecutionContextInner::new(
                    action_state,
                    self.buffers.clone(),
                    Arc::clone(&self.config),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                    workspace_snapshot,
                    Arc::clone(&self.keymaps),
                    self.globals.clone(),
                );

                let plugin =
                    self.plugins.plugin_mut_for_action(invocation.action).ok_or_else(|| {
                        RunnerError::PluginAction {
                            action: invocation.action,
                            source: anyhow::anyhow!("No plugin registered for action"),
                            location: location!(),
                        }
                    })?;

                let handle_result = plugin
                    .handle_action(&invocation.action, payload.as_ref(), &mut plugin_ctx)
                    .map_err(|err| match err {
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
                    });
                // Drain queued ops.
                plugin_ctx.drain(&mut window_state.window).ok();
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
                    .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
                let widget_state =
                    keydo_core::window::WindowState::capture(&window_state.window, pending_keys);
                let mut widget_ctx = ExecutionContextInner::new(
                    widget_state,
                    self.buffers.clone(),
                    Arc::clone(&self.config),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                    workspace_snapshot,
                    Arc::clone(&self.keymaps),
                    self.globals.clone(),
                );

                let mut entry = window_state.window.get_focus_entry_mut(target.id).context(
                    MissingWidgetForActionSnafu {
                        action: invocation.action,
                        widget_id: target.id.widget_id(),
                    },
                )?;

                let outcome = {
                    let widget = entry.widget_mut();
                    (handler)(
                        &mut *widget,
                        target.id.widget_id(),
                        payload.as_ref(),
                        &mut widget_ctx,
                    )
                }
                .context(WidgetActionSnafu { action: invocation.action })?;

                widget_ctx.drain(&mut window_state.window).context(WindowCommandsSnafu)?;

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
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
        let Some(mut claim) = window_state.active_claim.take() else { return Ok(()) };

        let target = window_state.window.focused_widget();
        let workspace_snapshot = self
            .workspace_cache
            .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
        let claim_state = keydo_core::window::WindowState::capture(
            &window_state.window,
            window_state.pending_keys.snapshot(),
        );
        let mut ctx = ExecutionContextInner::new(
            claim_state,
            self.buffers.clone(),
            Arc::clone(&self.config),
            Arc::clone(&self.runtime),
            dispatch.clone(),
            self.actions.as_ref(),
            self.server_snapshot.clone(),
            workspace_snapshot,
            Arc::clone(&self.keymaps),
            self.globals.clone(),
        );

        let Some(mut entry) = window_state.window.get_focus_entry_mut(target.id) else {
            tracing::warn!(
                window_id,
                widget_id = target.id.widget_id(),
                "active claim dropped: focused widget vanished before the next key"
            );
            return Ok(());
        };

        let flow = {
            let widget = entry.widget_mut();
            claim(&mut *widget, target.id.widget_id(), &mut ctx, chord)
        };

        ctx.drain(&mut window_state.window).context(WindowCommandsSnafu)?;

        if flow == Flow::Continue {
            window_state.active_claim = Some(claim);
        }

        Ok(())
    }

    fn dispatch_bus(&self, window_id: WindowId) -> DispatchBus {
        DispatchBus::new(window_id, self.dispatch_sink.clone())
    }

    /// Drain each buffer's edit outbox and dispatch one `EditedBuffer` per edit on
    /// `window_id`'s bus.
    fn flush_buffer_edits(&self, window_id: WindowId) {
        let bus = self.dispatch_bus(window_id);
        for buffer in self.buffers.values() {
            for edit in buffer.write().take_pending_edits() {
                bus.dispatch_event::<EditedBuffer>(edit);
            }
        }
    }

    fn notify(&self, window_id: WindowId, notification: Notification) {
        self.dispatch_bus(window_id).dispatch_event::<UserNotification>(notification);
    }

    fn notify_error(&self, window_id: WindowId, message: impl Into<String>) {
        self.notify(window_id, Notification::error(message));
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
            .snapshot_for_window(window_state.window.active_buffer_id, &self.buffers);
        let render_state = keydo_core::window::WindowState::capture(
            &window_state.window,
            window_state.pending_keys.snapshot(),
        );
        let render_ctx = RenderContext::new(
            render_state,
            &self.buffers,
            &self.config,
            &self.runtime,
            Arc::clone(&self.gutters),
            Arc::clone(&self.decorations),
            Arc::clone(&self.actions),
            Arc::clone(&self.keymaps),
            workspace,
        );
        let cursor = window_state.window.render(&render_ctx, &mut buffer, area);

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
                client.exit(context::current()).await.context(ExitRpcSnafu { window_id })?;
                self.windows.remove(&window_id);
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

pub struct RunnerDispatchSink {
    tx: mpsc::UnboundedSender<ServerMsg>,
}

impl RunnerDispatchSink {
    pub fn new(tx: mpsc::UnboundedSender<ServerMsg>) -> Self {
        Self { tx }
    }
}

impl DispatchSink for RunnerDispatchSink {
    fn dispatch(&self, window_id: WindowId, message: DispatchMessage) {
        if self.tx.send(ServerMsg::Dispatch { window_id, message }).is_err() {
            tracing::error!("Failed to dispatch message for window {window_id}");
        }
    }
}
