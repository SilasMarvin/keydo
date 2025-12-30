use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionRegistry;
use keydo_core::action::resolve_dispatch;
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
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::server::ServerSnapshot;
use keydo_core::settings::GlobalSettings;
use keydo_core::term::TerminalEvent;
use keydo_core::tui::widget::FocusRenderContext;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetRenderInfo;
use keydo_core::window::ActiveWidget;
use keydo_core::window::Window;
use keydo_core::window::WindowControl;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOpened;
use keydo_core::window::WindowSnapshot;
use keydo_server_common::ActionRequest;
use keydo_server_common::ClientEvent;
use keydo_server_common::KeydoClientClient;
use keydo_server_common::RenderResult;
use keydo_server_common::ServerResponse;
use snafu::Snafu;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tarpc::tokio_util;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_serde::formats::Json;

#[derive(Debug, Snafu)]
pub enum HandlerError {
    #[snafu(display("Unknown window id {window_id}"))]
    UnknownWindow { window_id: WindowId },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub enum ServerMsg {
    Init {
        width: u16,
        height: u16,
        callback_socket: PathBuf,
        reply: oneshot::Sender<ServerResponse<WindowId>>,
    },
    ClientEvent {
        window_id: WindowId,
        event: ClientEvent,
        reply: oneshot::Sender<ServerResponse<()>>,
    },
    DispatchAction {
        window_id: WindowId,
        request: ActionRequest,
        reply: oneshot::Sender<ServerResponse<()>>,
    },
    Dispatch {
        window_id: WindowId,
        message: DispatchMessage,
    },
}

pub struct WindowState {
    pub window: Window,
    pub pending_keys: Vec<KeyChord>,
    pub client: KeydoClientClient,
    pub exit_on_mode_change_from: Option<ModeId>,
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
}

impl ServerRunner {
    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        settings: Arc<GlobalSettings>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
        server_snapshot: ServerSnapshot,
        dispatch_sink: Arc<dyn DispatchSink>,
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
        }
    }

    pub async fn run(mut self, mut rx: mpsc::UnboundedReceiver<ServerMsg>) {
        while let Some(msg) = rx.recv().await {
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
                ServerMsg::ClientEvent { window_id, event, reply } => {
                    let span = tracing::info_span!("server_client_event", window_id = window_id);
                    let _guard = span.enter();
                    let response = self.handle_client_event(window_id, event).await;
                    let _ = reply.send(response);
                }
                ServerMsg::DispatchAction { window_id, request, reply } => {
                    let span = tracing::info_span!("server_action_request", window_id = window_id);
                    let _guard = span.enter();
                    let response = self.handle_action_request(window_id, request).await;
                    let _ = reply.send(response);
                }
                ServerMsg::Dispatch { window_id, message } => {
                    let span = tracing::info_span!("server_dispatch", window_id = window_id);
                    let _guard = span.enter();
                    if let Err(err) = self.handle_dispatch(window_id, message).await {
                        tracing::error!("Dispatch error for window {window_id}: {err}");
                    }
                }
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
            },
        );
        self.dispatch_bus(window_id).dispatch_event::<WindowOpened>(window_id);

        ServerResponse::Ok(window_id)
    }

    async fn handle_client_event(
        &mut self,
        window_id: WindowId,
        event: ClientEvent,
    ) -> ServerResponse<()> {
        if let Err(err) = match event {
            ClientEvent::Term(term_event) => self.handle_term(window_id, term_event),
        } {
            return ServerResponse::Err(err.to_string());
        }

        match self.push_render(window_id).await {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err),
        }
    }

    async fn handle_action_request(
        &mut self,
        window_id: WindowId,
        request: ActionRequest,
    ) -> ServerResponse<()> {
        let invocation = match request {
            ActionRequest::CommandLine(request) => {
                let command_line = request.command_line();
                tracing::info!(
                    "Dispatching action command line for window {window_id}: {command_line}"
                );
                let invocation = match self.actions.parse_command_line(command_line) {
                    Ok(invocation) => invocation,
                    Err(err) => return ServerResponse::Err(err.to_string()),
                };
                let Some(mut invocation) = invocation else {
                    return ServerResponse::Err("Command line was empty".to_string());
                };
                let registered = match self.actions.get(&invocation.action) {
                    Some(registered) => registered,
                    None => {
                        return ServerResponse::Err(format!(
                            "Action resolved to missing registration: {:?}",
                            invocation.action
                        ));
                    }
                };
                invocation.dispatch = match resolve_dispatch(
                    registered.kind(),
                    registered.dispatch,
                    request.dispatch(),
                ) {
                    Ok(dispatch) => dispatch,
                    Err(err) => return ServerResponse::Err(err.to_string()),
                };
                invocation
            }
            ActionRequest::TypedPlugin(request) => {
                let action = request.action();
                tracing::info!("Dispatching typed plugin action for window {window_id}: {action}");
                let Some(action_id) = self.actions.find_id(action) else {
                    return ServerResponse::Err(format!("Unknown action: {action}"));
                };
                let Some(registered) = self.actions.get(&action_id) else {
                    return ServerResponse::Err(format!(
                        "Action resolved to missing registration: {:?}",
                        action_id
                    ));
                };
                if !matches!(registered.kind(), keydo_core::action::ActionKind::Plugin) {
                    return ServerResponse::Err(format!("Action {action} is not a plugin action"));
                }
                let params = match (registered.decode_params)(request.params().clone()) {
                    Ok(params) => params,
                    Err(err) => return ServerResponse::Err(err.to_string()),
                };
                ActionInvocation { action: action_id, params, dispatch: None }
            }
            ActionRequest::TypedWidget(request) => {
                let action = request.action();
                tracing::info!("Dispatching typed widget action for window {window_id}: {action}");
                let Some(action_id) = self.actions.find_id(action) else {
                    return ServerResponse::Err(format!("Unknown action: {action}"));
                };
                let Some(registered) = self.actions.get(&action_id) else {
                    return ServerResponse::Err(format!(
                        "Action resolved to missing registration: {:?}",
                        action_id
                    ));
                };
                if !matches!(registered.kind(), keydo_core::action::ActionKind::Widget { .. }) {
                    return ServerResponse::Err(format!("Action {action} is not a widget action"));
                }
                let params = match (registered.decode_params)(request.params().clone()) {
                    Ok(params) => params,
                    Err(err) => return ServerResponse::Err(err.to_string()),
                };
                let dispatch = match resolve_dispatch(
                    registered.kind(),
                    registered.dispatch,
                    request.dispatch(),
                ) {
                    Ok(dispatch) => dispatch,
                    Err(err) => return ServerResponse::Err(err.to_string()),
                };
                ActionInvocation { action: action_id, params, dispatch }
            }
        };

        match self.handle_dispatch(window_id, DispatchMessage::Action(invocation)).await {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err),
        }
    }

    async fn handle_dispatch(
        &mut self,
        window_id: WindowId,
        message: DispatchMessage,
    ) -> Result<(), String> {
        match &message {
            DispatchMessage::Event(event) => {
                tracing::info!("Dispatching event for window {window_id}: {:?}", event.event_type);
            }
            DispatchMessage::Action(invocation) => {
                tracing::info!(
                    "Dispatching action for window {window_id}: {}",
                    invocation.action.as_str()
                );
            }
            DispatchMessage::WindowControl(control) => {
                tracing::info!("Dispatching window control for window {window_id}: {control:?}");
            }
        }
        let dispatch = self.dispatch_bus(window_id);
        match message {
            DispatchMessage::Event(event) => {
                if let Err(err) = self.process_event(window_id, &event, &dispatch) {
                    return Err(err.to_string());
                }
            }
            DispatchMessage::Action(invocation) => {
                if let Err(err) = self.dispatch_invocation(window_id, &invocation, &dispatch) {
                    return Err(err.to_string());
                }
            }
            DispatchMessage::WindowControl(control) => {
                if let Err(err) = self.handle_window_control(window_id, control).await {
                    return Err(err.to_string());
                }
            }
        }

        self.push_render(window_id).await
    }

    fn handle_term(
        &mut self,
        window_id: WindowId,
        term_event: CrosstermEvent,
    ) -> Result<(), HandlerError> {
        let dispatch = self.dispatch_bus(window_id);
        if let CrosstermEvent::Resize(width, height) = term_event {
            let window_state = self
                .windows
                .get_mut(&window_id)
                .ok_or(HandlerError::UnknownWindow { window_id })?;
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
            let window_state = self
                .windows
                .get_mut(&window_id)
                .ok_or(HandlerError::UnknownWindow { window_id })?;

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
                                dispatch.clone(),
                                self.actions.as_ref(),
                                self.server_snapshot.clone(),
                            );
                            handler(&mut keybind_ctx).map_err(|err| HandlerError::Whatever {
                                message: "Inline key binding failed".to_string(),
                                source: Some(err.into()),
                            })?;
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
    ) -> anyhow::Result<()> {
        let Some(window_state) = self.windows.get_mut(&window_id) else {
            anyhow::bail!("Unknown window id {window_id}");
        };

        let mut plugin_ctx = PluginExecutionContext::new(
            &mut window_state.window,
            &mut self.buffers,
            self.settings.as_ref(),
            dispatch.clone(),
            self.actions.as_ref(),
            self.server_snapshot.clone(),
        );
        for plugin in self.plugins.iter_mut() {
            plugin.handle_event(event.event_type, &*event.payload, &mut plugin_ctx)?;
        }

        window_state.window.dispatch_widget_event(
            event,
            &mut self.buffers,
            self.settings.as_ref(),
            dispatch,
            self.actions.as_ref(),
            self.server_snapshot.clone(),
        )?;

        Ok(())
    }

    fn dispatch_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> anyhow::Result<()> {
        let registered = self
            .actions
            .get(&invocation.action)
            .ok_or_else(|| anyhow::anyhow!("Unknown action {:?}", invocation.action))?;

        let Some(window_state) = self.windows.get_mut(&window_id) else {
            anyhow::bail!("Unknown window id {window_id}");
        };

        let payload = {
            let mut keybind_ctx = KeybindExecutionContext::new(
                &mut window_state.window,
                &mut self.buffers,
                self.settings.as_ref(),
                dispatch.clone(),
                self.actions.as_ref(),
                self.server_snapshot.clone(),
            );
            invocation.params.evaluate(&mut keybind_ctx)
        };

        if payload.as_ref().type_id() != registered.params_type {
            return Err(anyhow::anyhow!(
                "Payload type mismatch for action {:?}",
                invocation.action
            ));
        }

        match &registered.kind {
            keydo_core::action::ActionKind::Plugin => {
                let mut plugin_ctx = PluginExecutionContext::new(
                    &mut window_state.window,
                    &mut self.buffers,
                    self.settings.as_ref(),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                );

                for plugin in self.plugins.iter_mut() {
                    if plugin.handle_action(
                        &invocation.action,
                        payload.as_ref(),
                        &mut plugin_ctx,
                    )? {
                        return Ok(());
                    }
                }

                Ok(())
            }
            keydo_core::action::ActionKind::Widget { handler, bindings } => {
                let widget_dispatch = invocation
                    .dispatch
                    .ok_or_else(|| anyhow::anyhow!("Missing dispatch for widget action"))?;
                let target = match widget_dispatch {
                    keydo_core::action::WidgetDispatch::Focused => {
                        window_state.window.focused_widget()?
                    }
                    keydo_core::action::WidgetDispatch::Main => {
                        let id = window_state
                            .window
                            .main_widget_id()
                            .ok_or_else(|| anyhow::anyhow!("Main widget not set"))?;
                        window_state.window.active_widget(id)?
                    }
                    keydo_core::action::WidgetDispatch::FocusStackMostRecent => {
                        window_state.window.focus_stack_most_recent()?
                    }
                };

                if !bindings.iter().any(|ctx| {
                    ctx.widget_type == target.widget_type
                        && (ctx.mode.is_none() || ctx.mode == Some(target.mode))
                }) {
                    anyhow::bail!(
                        "Widget action {:?} invoked in wrong context (mode {:?}, widget {:?})",
                        invocation.action,
                        target.mode,
                        target.widget_type
                    );
                }

                let snapshot = WindowSnapshot::new(&window_state.window);
                let mut commands = Vec::new();
                let mut widget_ctx = InputContext::new(
                    &mut self.buffers,
                    snapshot,
                    &mut commands,
                    self.settings.as_ref(),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                );

                let Some(entry) = window_state.window.get_focus_entry_mut(target.id) else {
                    anyhow::bail!(
                        "Widget action target widget {:?} not found for invocation {:?}",
                        target.id,
                        invocation.action
                    );
                };

                (handler)(&mut *entry.widget, target.id, payload.as_ref(), &mut widget_ctx)?;
                window_state.window.apply_commands(
                    &mut commands,
                    &mut self.buffers,
                    self.settings.as_ref(),
                    dispatch,
                )?;

                Ok(())
            }
        }
    }

    fn dispatch_bus(&self, window_id: WindowId) -> DispatchBus {
        DispatchBus::new(window_id, self.dispatch_sink.clone())
    }

    fn do_render(&mut self, window_id: WindowId) -> Result<(RenderResult, ModeId), String> {
        let Some(window_state) = self.windows.get_mut(&window_id) else {
            return Err(format!("Unknown window id {window_id}"));
        };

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
            snapshot.clone(),
            self.settings.as_ref(),
            WidgetRenderInfo { id: initial_focus.id, widget_type: initial_focus.widget_type },
        );
        let mut focus_ctx =
            FocusRenderContext::new(&self.buffers, snapshot, self.settings.as_ref(), initial_focus);
        let cursor = window_state.window.render(&mut buffer, area, &mut render_ctx, &mut focus_ctx);

        Ok((RenderResult { buffer, cursor }, initial_focus.mode))
    }

    async fn push_render(&mut self, window_id: WindowId) -> Result<(), String> {
        let (render, mode) = self.do_render(window_id)?;
        let (client, exit_mode) = {
            let Some(window_state) = self.windows.get(&window_id) else {
                return Err(format!("Unknown window id {window_id}"));
            };
            (window_state.client.clone(), window_state.exit_on_mode_change_from)
        };
        if let Some(exit_mode) = exit_mode {
            if mode != exit_mode {
                client
                    .exit(context::current())
                    .await
                    .map_err(|err| format!("Failed to request client exit: {err:?}"))?;
                self.windows.remove(&window_id);
                return Ok(());
            }
        }

        client
            .render(context::current(), render)
            .await
            .map_err(|err| format!("Failed to push render: {err:?}"))?;
        Ok(())
    }

    async fn handle_window_control(
        &mut self,
        window_id: WindowId,
        control: WindowControl,
    ) -> Result<(), HandlerError> {
        match control {
            WindowControl::ExitOnModeChangeFrom(mode) => {
                let Some(window_state) = self.windows.get_mut(&window_id) else {
                    return Err(HandlerError::UnknownWindow { window_id });
                };
                window_state.exit_on_mode_change_from = Some(mode);
            }
            WindowControl::CloseWindow => {
                let client = match self.windows.get(&window_id) {
                    Some(window_state) => window_state.client.clone(),
                    None => return Err(HandlerError::UnknownWindow { window_id }),
                };
                client.exit(context::current()).await.map_err(|err| HandlerError::Whatever {
                    message: format!("Failed to request client exit: {err:?}"),
                    source: None,
                })?;
                self.windows.remove(&window_id);
            }
        }
        Ok(())
    }
}

async fn connect_client(callback_socket: PathBuf) -> anyhow::Result<KeydoClientClient> {
    let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
    let conn = UnixStream::connect(&callback_socket).await?;
    let transport = serde_transport::new(codec_builder.new_framed(conn), Json::default());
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
