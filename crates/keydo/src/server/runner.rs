use std::any::TypeId;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRegistry;
use keydo_core::action::ActionRequest;
use keydo_core::buffer::BufferMap;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::Event;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeybindExecutionContext;
use keydo_core::keymap::KeymapMatch;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginDispatchError;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::server::ServerSnapshot;
use keydo_core::settings::GlobalSettings;
use keydo_core::term::TerminalEvent;
use keydo_core::tui::widget::CurrentWidget;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::ActiveWidget;
use keydo_core::window::Window;
use keydo_core::window::WindowCommandError;
use keydo_core::window::WindowControl;
use keydo_core::window::WindowEventDispatchError;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core::window::WindowSnapshot;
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

    #[snafu(display("Main widget not set for action {action:?}"))]
    MissingMainWidget {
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
        source: PluginDispatchError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Widget event handler failed"))]
    WidgetEvent {
        source: WindowEventDispatchError,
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
        source: WindowCommandError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Window operation failed"))]
    Window {
        source: keydo_core::window::WindowError,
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
        reply: oneshot::Sender<ServerResponse<WindowId>>,
    },
    /// Client-side input or terminal events destined for a specific window.
    ClientEvent { window_id: WindowId, event: ClientEvent },
    /// RPC-originated action request. Resolved and validated by the runner before dispatch.
    ///
    /// Kept separate from Dispatch to ensure action resolution happens server-side and to
    /// avoid requiring clients to construct ActionInvocation values.
    DispatchAction { window_id: WindowId, request: ActionRequest },
    /// Internal dispatch message produced by the dispatch bus once inputs are resolved.
    Dispatch { window_id: WindowId, message: DispatchMessage },
}

pub struct WindowState {
    pub window: Window,
    pub pending_keys: Vec<KeyChord>,
    pub client: KeydoClientClient,
    pub exit_on_mode_change_from: Option<ModeId>,
    pub last_buffer: Option<ratatui::buffer::Buffer>,
}

pub struct ServerRunner {
    buffers: BufferMap,
    plugins: Vec<Box<dyn RunnablePlugin>>,
    settings: Arc<GlobalSettings>,
    actions: Arc<ActionRegistry>,
    keymaps: Arc<KeymapRegistry>,
    server_snapshot: ServerSnapshot,
    windows: AHashMap<WindowId, WindowState>,
    dispatch_sink: Arc<dyn DispatchSink>,
    runtime: Arc<GlobalRuntime>,
}

impl ServerRunner {
    const MAX_BATCH: usize = 256;

    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        settings: Arc<GlobalSettings>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
        server_snapshot: ServerSnapshot,
        dispatch_sink: Arc<dyn DispatchSink>,
        runtime: Arc<GlobalRuntime>,
    ) -> Self {
        Self {
            buffers: BufferMap::default(),
            plugins,
            settings,
            actions,
            keymaps,
            server_snapshot,
            windows: AHashMap::new(),
            dispatch_sink,
            runtime,
        }
    }

    pub async fn run(mut self, mut rx: mpsc::UnboundedReceiver<ServerMsg>) {
        while let Some(first) = rx.recv().await {
            let mut batch = Vec::with_capacity(Self::MAX_BATCH);
            batch.push(first);

            let mut disconnected = false;
            while batch.len() < Self::MAX_BATCH {
                match rx.try_recv() {
                    Ok(msg) => batch.push(msg),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }

            let mut render_windows = HashSet::new();

            for msg in batch {
                match msg {
                    ServerMsg::Init { width, height, callback_socket, reply } => {
                        let span = tracing::info_span!(
                            "server_init",
                            width = width,
                            height = height,
                            callback_socket = %callback_socket.display()
                        );
                        let _guard = span.enter();
                        let response = self.handle_init(width, height, callback_socket).await;
                        let _ = reply.send(response);
                    }
                    ServerMsg::ClientEvent { window_id, event } => {
                        let span =
                            tracing::info_span!("server_client_event", window_id = window_id);
                        let _guard = span.enter();
                        if let Err(e) = self.handle_client_event(window_id, event) {
                            tracing::error!("Error handling client event {e:?}");
                        }
                        if self.windows.contains_key(&window_id) {
                            render_windows.insert(window_id);
                        }
                    }
                    ServerMsg::DispatchAction { window_id, request } => {
                        let span =
                            tracing::info_span!("server_action_request", window_id = window_id);
                        let _guard = span.enter();
                        let response = self.handle_action_request(window_id, request).await;
                        let should_render = matches!(response, ServerResponse::Ok(()));
                        if !should_render {
                            if let ServerResponse::Err(err) = response {
                                tracing::warn!("Action request rejected: {err}");
                            }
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
    ) -> ServerResponse<WindowId> {
        let client = match connect_client(callback_socket).await {
            Ok(client) => client,
            Err(err) => {
                return ServerResponse::Err(err.to_string());
            }
        };

        let window = Window::new(width, height);
        let window_id = window.id;

        self.windows.insert(
            window_id,
            WindowState {
                window,
                pending_keys: Vec::new(),
                client,
                exit_on_mode_change_from: None,
                last_buffer: None,
            },
        );
        self.dispatch_bus(window_id).dispatch_event::<WindowOpened>(window_id);

        ServerResponse::Ok(window_id)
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
            Err(err) => return ServerResponse::Err(err.to_string()),
        };
        let Some(invocation) = invocation else {
            return ServerResponse::Err(
                "Command line was empty (expected an action id)".to_string(),
            );
        };

        match self.handle_dispatch(window_id, DispatchMessage::Action(invocation)).await {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err.to_string()),
        }
    }

    async fn handle_dispatch(
        &mut self,
        window_id: WindowId,
        message: DispatchMessage,
    ) -> Result<(), RunnerError> {
        let dispatch = self.dispatch_bus(window_id);
        match message {
            DispatchMessage::Event(event) => {
                tracing::info!("Dispatching event for window {window_id}: {:?}", event.event_type);
                self.process_event(window_id, &event, &dispatch)?;
            }
            DispatchMessage::Action(invocation) => {
                tracing::info!(
                    "Dispatching action for window {window_id}: {}",
                    invocation.action.as_str()
                );
                if let Err(err) = self.dispatch_invocation(window_id, &invocation, &dispatch) {
                    self.notify_error(window_id, format!("Action failed: {err}"));
                    return Err(err);
                }
            }
            DispatchMessage::WindowControl(control) => {
                tracing::info!("Dispatching window control for window {window_id}: {control:?}");
                self.handle_window_control(window_id, control).await?;
            }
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
            dispatch.dispatch_event::<TerminalEvent>(term_event);
            return Ok(());
        }

        let chord = match term_event {
            CrosstermEvent::Key(k) => KeyChord::from_key_event(k),
            _ => None,
        };

        if let Some(chord) = chord {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

            let active = match window_state.window.focused_widget() {
                Ok(active) => active,
                Err(err) => {
                    tracing::error!("No focused widget while handling term event: {err:#}");
                    dispatch.dispatch_event::<TerminalEvent>(term_event);
                    return Ok(());
                }
            };

            let trie = self.keymaps.build_trie_for_mode(active.widget_type, &active.mode);

            window_state.pending_keys.push(chord);
            match trie.r#match(&window_state.pending_keys) {
                KeymapMatch::NoMatch => {
                    window_state.pending_keys.clear();
                    dispatch.dispatch_event::<TerminalEvent>(term_event);
                }
                KeymapMatch::Prefix => {}
                KeymapMatch::Exact { invocation } | KeymapMatch::ExactAndPrefix { invocation } => {
                    window_state.pending_keys.clear();
                    match invocation {
                        BindingInvocation::Action(invocation) => {
                            dispatch.dispatch_action(invocation.clone());
                        }
                        BindingInvocation::Inline(handler) => {
                            let mut keybind_ctx = KeybindExecutionContext::new(
                                &mut window_state.window,
                                &mut self.buffers,
                                self.settings.as_ref(),
                                Arc::clone(&self.runtime),
                                dispatch.clone(),
                                self.actions.as_ref(),
                                self.server_snapshot.clone(),
                            );
                            handler(&mut keybind_ctx).context(InlineKeybindingSnafu)?;
                        }
                    }
                }
            }

            return Ok(());
        }

        dispatch.dispatch_event::<TerminalEvent>(term_event);
        Ok(())
    }

    fn process_event(
        &mut self,
        window_id: WindowId,
        event: &Event,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let mut plugin_ctx = PluginExecutionContext::new(
            &mut window_state.window,
            &mut self.buffers,
            self.settings.as_ref(),
            Arc::clone(&self.runtime),
            dispatch.clone(),
            self.actions.as_ref(),
            self.server_snapshot.clone(),
        );
        for plugin in self.plugins.iter_mut() {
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
                            source: err,
                            location: location!(),
                        });
                    }
                }
            }
        }

        window_state
            .window
            .dispatch_widget_event(
                event,
                &mut self.buffers,
                self.settings.as_ref(),
                Arc::clone(&self.runtime),
                dispatch,
                self.actions.as_ref(),
                self.server_snapshot.clone(),
            )
            .context(WidgetEventSnafu)?;

        Ok(())
    }

    fn dispatch_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let registered = self
            .actions
            .get(&invocation.action)
            .context(UnknownActionSnafu { action: invocation.action })?;

        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let payload = {
            let mut keybind_ctx = KeybindExecutionContext::new(
                &mut window_state.window,
                &mut self.buffers,
                self.settings.as_ref(),
                Arc::clone(&self.runtime),
                dispatch.clone(),
                self.actions.as_ref(),
                self.server_snapshot.clone(),
            );
            invocation.params.evaluate(&mut keybind_ctx)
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
            keydo_core::action::ActionKind::Plugin => {
                let mut plugin_ctx = PluginExecutionContext::new(
                    &mut window_state.window,
                    &mut self.buffers,
                    self.settings.as_ref(),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                );

                for plugin in self.plugins.iter_mut() {
                    match plugin.handle_action(
                        &invocation.action,
                        payload.as_ref(),
                        &mut plugin_ctx,
                    ) {
                        Ok(true) => return Ok(()),
                        Ok(false) => {}
                        Err(err) => match err {
                            PluginDispatchError::ActionHandlerFailed { source, .. } => {
                                return Err(RunnerError::PluginAction {
                                    action: invocation.action,
                                    source,
                                    location: location!(),
                                });
                            }
                            _ => {
                                tracing::error!("Plugin action dispatch failed: {err}");
                                return Err(RunnerError::PluginDispatch {
                                    source: err,
                                    location: location!(),
                                });
                            }
                        },
                    }
                }

                Ok(())
            }
            keydo_core::action::ActionKind::Widget { handler, bindings } => {
                let widget_dispatch = invocation
                    .dispatch
                    .context(MissingDispatchSnafu { action: invocation.action })?;
                let target = match widget_dispatch {
                    keydo_core::action::WidgetDispatch::Focused => {
                        window_state.window.focused_widget().context(WindowSnafu)?
                    }
                    keydo_core::action::WidgetDispatch::Main => {
                        let id = window_state
                            .window
                            .main_widget_id()
                            .context(MissingMainWidgetSnafu { action: invocation.action })?;
                        window_state.window.active_widget(id).context(WindowSnafu)?
                    }
                    keydo_core::action::WidgetDispatch::FocusStackMostRecent => {
                        window_state.window.focus_stack_most_recent().context(WindowSnafu)?
                    }
                };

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

                let snapshot = WindowSnapshot::new(&window_state.window);
                let mut commands = Vec::new();
                let mut widget_ctx = InputContext::new(
                    &mut self.buffers,
                    snapshot,
                    &mut commands,
                    self.settings.as_ref(),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                );

                let mut entry = window_state.window.get_focus_entry_mut(target.id).context(
                    MissingWidgetForActionSnafu { action: invocation.action, widget_id: target.id },
                )?;

                (handler)(entry.widget_mut(), target.id, payload.as_ref(), &mut widget_ctx)
                    .context(WidgetActionSnafu { action: invocation.action })?;

                window_state
                    .window
                    .apply_commands(
                        &mut commands,
                        &mut self.buffers,
                        self.settings.as_ref(),
                        dispatch,
                    )
                    .context(WindowCommandsSnafu)?;

                Ok(())
            }
        }
    }

    fn dispatch_bus(&self, window_id: WindowId) -> DispatchBus {
        DispatchBus::new(window_id, self.dispatch_sink.clone())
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
    ) -> Result<
        (ratatui::buffer::Buffer, Option<keydo_core::window::CursorRenderInfo>, ModeId),
        RunnerError,
    > {
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let area = ratatui::layout::Rect {
            x: 0,
            y: 0,
            width: window_state.window.width,
            height: window_state.window.height,
        };
        let mut buffer = ratatui::buffer::Buffer::empty(area);

        let snapshot = WindowSnapshot::new(&window_state.window);
        let initial_focus = snapshot
            .focused_widget
            .or(snapshot.main_widget)
            .or_else(|| {
                window_state
                    .window
                    .focus_stack
                    .last()
                    .copied()
                    .and_then(|id| window_state.window.active_widget(id).ok())
            })
            .unwrap_or_else(|| ActiveWidget {
                id: 0,
                widget_type: std::any::TypeId::of::<()>(),
                mode: ModeId::new("core.unknown"),
            });
        let mut render_ctx = RenderContext::new(
            &self.buffers,
            snapshot,
            self.settings.as_ref(),
            &self.runtime,
            CurrentWidget::Focus(initial_focus),
        );
        let cursor = window_state.window.render(&mut buffer, area, &mut render_ctx);

        Ok((buffer, cursor, initial_focus.mode))
    }

    async fn push_render(&mut self, window_id: WindowId) -> Result<(), RunnerError> {
        let (buffer, cursor, mode) = self.do_render(window_id)?;
        let (client, exit_mode) = {
            let window_state =
                self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;
            (window_state.client.clone(), window_state.exit_on_mode_change_from)
        };
        if let Some(exit_mode) = exit_mode {
            if mode != exit_mode {
                client.exit(context::current()).await.context(ExitRpcSnafu { window_id })?;
                self.windows.remove(&window_id);
                return Ok(());
            }
        }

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

    async fn handle_window_control(
        &mut self,
        window_id: WindowId,
        control: WindowControl,
    ) -> Result<(), RunnerError> {
        match control {
            WindowControl::ExitOnModeChangeFrom(mode) => {
                let window_state =
                    self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
                window_state.exit_on_mode_change_from = Some(mode);
            }
            WindowControl::CloseWindow => {
                let client = self
                    .windows
                    .get(&window_id)
                    .context(UnknownWindowSnafu { window_id })?
                    .client
                    .clone();
                client.exit(context::current()).await.context(ExitRpcSnafu { window_id })?;
                self.windows.remove(&window_id);
            }
        }
        Ok(())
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
