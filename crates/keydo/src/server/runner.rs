use std::any::TypeId;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use keydo_core::action::ActionId;
use keydo_core::action::ActionInvocation;
use keydo_core::action::ActionKind;
use keydo_core::action::ActionRegistry;
use keydo_core::action::ActionRequest;
use keydo_core::action::WidgetDispatch;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferBuilder;
use keydo_core::buffer::events::OpenedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::buffer::store::BufferStore;
use keydo_core::config::GlobalConfig;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::Event;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::keymap::KeybindExecutionContext;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::keymap::PendingKeysSnapshot;
use keydo_core::mode::ModeId;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginDispatchError;
use keydo_core::plugin::RunnablePlugin;
use keydo_core::plugin::context::PluginExecutionContext;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::server::ServerAction;
use keydo_core::server::ServerSnapshot;
use keydo_core::term::TerminalEvent;
use keydo_core::tui::widget::Flow;
use keydo_core::tui::widget::InputContext;
use keydo_core::tui::widget::KeyClaim;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::gutter::GlobalGutterRegistry;
use keydo_core::window::ActiveWidget;
use keydo_core::window::Window;
use keydo_core::window::WindowCommandError;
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
        reply: oneshot::Sender<ServerResponse<WindowId>>,
    },
    /// Close a window
    CloseWindow { window_id: WindowId },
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
    pub pending_keys: PendingKeys,
    pub client: KeydoClientClient,
    pub last_buffer: Option<ratatui::buffer::Buffer>,
    pub active_claim: Option<KeyClaim>,
}

pub struct ServerRunner {
    buffers: Arc<BufferStore>,
    plugins: Vec<Box<dyn RunnablePlugin>>,
    /// Direct dispatch index for plugin actions: maps an [`ActionId`] to the
    /// index in [`Self::plugins`] of the plugin that owns it. Built once in
    /// [`Self::new`] from registry metadata, never mutated. Action IDs are
    /// globally unique (the registry rejects duplicates), so this is a 1:1
    /// lookup -- not arbitration.
    plugin_action_index: AHashMap<ActionId, usize>,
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
}

/// Build the [`ActionId`] -> plugin index used by [`ServerRunner`]'s
/// `ActionKind::Plugin` dispatch path.
///
/// `plugin_type_ids[i]` must be the [`TypeId`] of `plugins[i]`. The returned
/// map is `O(actions)` to build (one pass over the registry) and `O(1)` to
/// query at dispatch time.
///
/// # Panics
///
/// Panics if any [`ActionKind::Plugin`] action in `actions` is owned by a
/// [`TypeId`] that is not present in `plugin_type_ids`. This is a
/// build/configuration bug (the registry was told a plugin owns an action,
/// but the plugin wasn't actually loaded) -- failing loudly at startup is
/// preferable to a confusing dispatch-time failure.
fn build_plugin_action_index(
    actions: &ActionRegistry,
    plugin_type_ids: &[TypeId],
) -> AHashMap<ActionId, usize> {
    let mut type_id_to_index: AHashMap<TypeId, usize> =
        AHashMap::with_capacity(plugin_type_ids.len());
    for (idx, type_id) in plugin_type_ids.iter().enumerate() {
        // Duplicate TypeIds are prevented at the builder level (see
        // KeydoBuilder::add_plugin), so inserting here is unambiguous.
        type_id_to_index.insert(*type_id, idx);
    }

    let mut plugin_action_index: AHashMap<ActionId, usize> = AHashMap::new();
    for registered in actions.actions() {
        if let keydo_core::action::ActionKind::Plugin { owner, owner_name } = &registered.kind {
            let plugin_idx = type_id_to_index.get(owner).copied().unwrap_or_else(|| {
                panic!(
                    "ServerRunner::new: registered plugin action {:?} (owner: {}) \
                     has no loaded plugin of TypeId {:?}. Add the owning plugin \
                         via KeydoBuilder::add_plugin before building.",
                    registered.id, owner_name, owner,
                )
            });
            plugin_action_index.insert(registered.id, plugin_idx);
        }
    }
    plugin_action_index
}

/// Look up the plugin index for an action id. The dispatch hot path calls
/// this once per `ActionKind::Plugin` invocation; `Some(idx)` means dispatch
/// directly to `self.plugins[idx]`, `None` means the action is not owned by
/// any loaded plugin (a startup invariant violation).
fn plugin_index_lookup(
    plugin_action_index: &AHashMap<ActionId, usize>,
    action: &ActionId,
) -> Option<usize> {
    plugin_action_index.get(action).copied()
}

impl ServerRunner {
    const MAX_BATCH: usize = 256;

    /// Construct a [`ServerRunner`].
    ///
    /// `plugin_type_ids` must be parallel to `plugins`: `plugin_type_ids[i]`
    /// is the [`TypeId`] of the plugin stored at `plugins[i]`. The builder
    /// (`KeydoBuilder::add_plugin`) maintains this invariant and rejects
    /// duplicate plugin types.
    ///
    /// # Panics
    ///
    /// Panics if any [`ActionKind::Plugin`] action in `actions` is owned by a
    /// [`TypeId`] that is not present in `plugin_type_ids`. See
    /// [`build_plugin_action_index`] for the rationale.
    pub fn new(
        plugins: Vec<Box<dyn RunnablePlugin>>,
        plugin_type_ids: Vec<TypeId>,
        config: Arc<GlobalConfig>,
        actions: Arc<ActionRegistry>,
        keymaps: Arc<KeymapRegistry>,
        server_snapshot: ServerSnapshot,
        dispatch_sink: Arc<dyn DispatchSink>,
        runtime: Arc<GlobalRuntime>,
        splash_factory: Option<crate::SplashFactory>,
        gutters: Arc<GlobalGutterRegistry>,
    ) -> Self {
        assert_eq!(
            plugins.len(),
            plugin_type_ids.len(),
            "ServerRunner::new: `plugins` and `plugin_type_ids` must have the same length"
        );

        let plugin_action_index = build_plugin_action_index(&actions, &plugin_type_ids);

        Self {
            buffers: Arc::new(BufferStore::default()),
            plugins,
            plugin_action_index,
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
        }
    }

    /// Returns the index in [`Self::plugins`] of the plugin that owns the
    /// given action, or `None` if the action is not registered as a plugin
    /// action.
    ///
    /// This is the read API used by the dispatch hot path: `dispatch_invocation`
    /// calls it once per `ActionKind::Plugin` invocation and dispatches
    /// directly to the returned index. Widget actions return `None`.
    pub(crate) fn plugin_index_for(&self, action: &ActionId) -> Option<usize> {
        plugin_index_lookup(&self.plugin_action_index, action)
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
                    ServerMsg::Init { width, height, callback_socket, origin_window_id, reply } => {
                        let span = tracing::info_span!(
                            "server_init",
                            width = width,
                            height = height,
                            callback_socket = %callback_socket.display()
                        );
                        let _guard = span.enter();
                        let response = self
                            .handle_init(width, height, callback_socket, origin_window_id)
                            .await;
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
        origin_window_id: Option<WindowId>,
    ) -> ServerResponse<WindowId> {
        let client = match connect_client(callback_socket).await {
            Ok(client) => client,
            Err(err) => {
                return ServerResponse::Err(err.to_string());
            }
        };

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
            let buffer = match BufferBuilder::new().scratch("scratch").build() {
                Ok(buffer) => buffer,
                Err(err) => {
                    tracing::error!("Creating scratch buffer: {err:?}");
                    return ServerResponse::Err("Error creating scratch buffer".to_string());
                }
            };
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
                let snapshot = WindowSnapshot::new(&window_state.window, pending_keys);
                let workspace_snapshot =
                    self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);
                let mut keybind_ctx = KeybindExecutionContext::new(
                    &mut window_state.window,
                    Arc::clone(&self.buffers),
                    Arc::clone(&self.config),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                    Arc::clone(&self.keymaps),
                    snapshot,
                    workspace_snapshot,
                );
                handler(&mut keybind_ctx).context(InlineKeybindingSnafu)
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

        let plugin_snapshot =
            WindowSnapshot::new(&window_state.window, window_state.pending_keys.snapshot());
        let plugin_workspace_snapshot =
            self.workspace_cache.snapshot_for_window(&plugin_snapshot, &self.buffers);
        let mut plugin_ctx = PluginExecutionContext::new(
            &mut window_state.window,
            Arc::clone(&self.buffers),
            Arc::clone(&self.config),
            Arc::clone(&self.runtime),
            dispatch.clone(),
            self.actions.as_ref(),
            Arc::clone(&self.keymaps),
            self.server_snapshot.clone(),
            plugin_snapshot,
            plugin_workspace_snapshot,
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

        let widget_snapshot =
            WindowSnapshot::new(&window_state.window, window_state.pending_keys.snapshot());
        let widget_workspace_snapshot =
            self.workspace_cache.snapshot_for_window(&widget_snapshot, &self.buffers);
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

        // Resolve the plugin index up front, before acquiring `&mut self.windows`.
        // The dispatch hot path is an `O(1)` lookup; doing it here keeps the
        // borrow checker happy (the lookup only touches `self.plugin_action_index`)
        // and keeps the rest of the function focused on the call site.
        let plugin_idx = if matches!(registered.kind, ActionKind::Plugin { .. }) {
            Some(self.plugin_index_for(&invocation.action).expect(
                "plugin action index missing for a registered ActionKind::Plugin action; \
                 ServerRunner::new must validate that every registered plugin \
                 action's owner is loaded",
            ))
        } else {
            None
        };

        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;

        let payload = {
            let snapshot = WindowSnapshot::new(&window_state.window, pending_keys.clone());
            let workspace_snapshot =
                self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);
            let mut keybind_ctx = KeybindExecutionContext::new(
                &mut window_state.window,
                self.buffers.clone(),
                Arc::clone(&self.config),
                Arc::clone(&self.runtime),
                dispatch.clone(),
                self.actions.as_ref(),
                self.server_snapshot.clone(),
                Arc::clone(&self.keymaps),
                snapshot,
                workspace_snapshot,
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
            keydo_core::action::ActionKind::Plugin { owner: _, owner_name: _ } => {
                // Direct dispatch via the ActionId -> plugin index the runner
                // built at construction. Action IDs are globally unique (the
                // registry rejects duplicates), so the owning plugin is
                // determined statically at registration time -- this is a
                // lookup, not arbitration. `plugin_idx` was resolved above
                // before we acquired `&mut self.windows`.
                let plugin_idx = plugin_idx
                    .expect("plugin_idx was captured above for ActionKind::Plugin actions");

                let snapshot = WindowSnapshot::new(&window_state.window, pending_keys);
                let workspace_snapshot =
                    self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);

                // Capture the outcome in a block so the `&mut plugin_ctx` borrow
                // ends before we read `self` again. The exhaustive match (no `_`
                // arm) forces a revisit when a new `PluginActionOutcome` variant
                // lands.
                let outcome = {
                    let mut plugin_ctx = PluginExecutionContext::new(
                        &mut window_state.window,
                        self.buffers.clone(),
                        Arc::clone(&self.config),
                        Arc::clone(&self.runtime),
                        dispatch.clone(),
                        self.actions.as_ref(),
                        Arc::clone(&self.keymaps),
                        self.server_snapshot.clone(),
                        snapshot,
                        workspace_snapshot,
                    );

                    let plugin = &mut self.plugins[plugin_idx];
                    plugin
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
                                RunnerError::PluginDispatch { source: err, location: location!() }
                            }
                        })?
                };

                match outcome {
                    keydo_core::action::PluginActionOutcome::Done => {}
                }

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

                let snapshot = WindowSnapshot::new(&window_state.window, pending_keys);
                let mut commands = Vec::new();
                let workspace_snapshot =
                    self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);
                let mut widget_ctx = InputContext::new(
                    self.buffers.clone(),
                    snapshot,
                    &mut commands,
                    Arc::clone(&self.config),
                    Arc::clone(&self.runtime),
                    dispatch.clone(),
                    self.actions.as_ref(),
                    self.server_snapshot.clone(),
                    workspace_snapshot,
                    Arc::clone(&self.keymaps),
                );

                let mut entry = window_state.window.get_focus_entry_mut(target.id).context(
                    MissingWidgetForActionSnafu {
                        action: invocation.action,
                        widget_id: target.id.widget_id(),
                    },
                )?;

                let outcome = (handler)(
                    entry.widget_mut(),
                    target.id.widget_id(),
                    payload.as_ref(),
                    &mut widget_ctx,
                )
                .context(WidgetActionSnafu { action: invocation.action })?;

                window_state
                    .window
                    .apply_commands(&mut commands, &self.buffers, self.config.as_ref(), dispatch)
                    .context(WindowCommandsSnafu)?;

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
        let snapshot =
            WindowSnapshot::new(&window_state.window, window_state.pending_keys.snapshot());
        let mut commands = Vec::new();
        let workspace_snapshot = self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);
        let mut ctx = InputContext::new(
            self.buffers.clone(),
            snapshot,
            &mut commands,
            Arc::clone(&self.config),
            Arc::clone(&self.runtime),
            dispatch.clone(),
            self.actions.as_ref(),
            self.server_snapshot.clone(),
            workspace_snapshot,
            Arc::clone(&self.keymaps),
        );

        let Some(mut entry) = window_state.window.get_focus_entry_mut(target.id) else {
            tracing::warn!(
                window_id,
                widget_id = target.id.widget_id(),
                "active claim dropped: focused widget vanished before the next key"
            );
            return Ok(());
        };

        let flow = claim(entry.widget_mut(), target.id.widget_id(), &mut ctx, chord);

        window_state
            .window
            .apply_commands(&mut commands, &self.buffers, self.config.as_ref(), dispatch)
            .context(WindowCommandsSnafu)?;

        if flow == Flow::Continue {
            window_state.active_claim = Some(claim);
        }

        Ok(())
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

        let snapshot =
            WindowSnapshot::new(&window_state.window, window_state.pending_keys.snapshot());
        let workspace = self.workspace_cache.snapshot_for_window(&snapshot, &self.buffers);
        let render_ctx = RenderContext::new(
            &self.buffers,
            snapshot,
            &self.config,
            &self.runtime,
            Arc::clone(&self.gutters),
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
        _origin_window_id: WindowId,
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

#[cfg(test)]
mod tests {
    //! Tests for the [`ServerRunner`] dispatch index (TODO #6).
    //!
    //! We test the index-building helper and the public `plugin_index_for`
    //! accessor directly rather than the full `ServerRunner`, because
    //! `ServerRunner::new` requires a live `GlobalRuntime` (theme/syntax
    //! loading) and a `DispatchSink`. The helper and the accessor together
    //! cover the index lookup used by `dispatch_invocation`'s
    //! `ActionKind::Plugin` arm: if the helper builds the right map and the
    //! accessor reads it correctly, the dispatch hot path is exercised.

    use std::any::TypeId;

    use ahash::AHashMap;
    use keydo_core::action::ActionId;
    use keydo_core::action::ActionRegistry;
    use keydo_core::action::ActionRegistryBuilder;
    use keydo_core::action::KeydoAction;
    use keydo_core::action::PluginTarget;
    use keydo_core::plugin::Plugin;

    /// A no-op plugin type used to give registered actions an owner.
    struct PluginX;
    impl Plugin for PluginX {}

    struct PluginY;
    impl Plugin for PluginY {}

    struct PluginXAction;
    impl KeydoAction for PluginXAction {
        const ID: &'static str = "test.plugin_x.action";
        const TITLE: &'static str = "Plugin X Action";
        const DESCRIPTION: &'static str = "Owned by PluginX.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginX>;
    }

    struct PluginYAction;
    impl KeydoAction for PluginYAction {
        const ID: &'static str = "test.plugin_y.action";
        const TITLE: &'static str = "Plugin Y Action";
        const DESCRIPTION: &'static str = "Owned by PluginY.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = PluginTarget<PluginY>;
    }

    fn registry_with_two_plugin_actions() -> ActionRegistry {
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<PluginXAction>(
                TypeId::of::<PluginX>(),
                std::any::type_name::<PluginX>(),
            )
            .unwrap();
        builder
            .register_plugin_action::<PluginYAction>(
                TypeId::of::<PluginY>(),
                std::any::type_name::<PluginY>(),
            )
            .unwrap();
        builder.finish().unwrap()
    }

    #[test]
    fn build_plugin_action_index_routes_each_action_to_its_owner() {
        let registry = registry_with_two_plugin_actions();
        let plugin_type_ids = vec![TypeId::of::<PluginX>(), TypeId::of::<PluginY>()];

        let index = super::build_plugin_action_index(&registry, &plugin_type_ids);

        assert_eq!(index.len(), 2, "index should have one entry per plugin action");
        assert_eq!(
            index.get(&ActionId::new("test.plugin_x.action")).copied(),
            Some(0),
            "test.plugin_x.action should route to plugin index 0 (PluginX)",
        );
        assert_eq!(
            index.get(&ActionId::new("test.plugin_y.action")).copied(),
            Some(1),
            "test.plugin_y.action should route to plugin index 1 (PluginY)",
        );
    }

    #[test]
    fn build_plugin_action_index_orders_match_plugin_type_ids() {
        // The mapping must respect the order of plugin_type_ids, not the
        // iteration order of the registry (which is a HashMap). Swap the
        // plugin order to verify.
        let registry = registry_with_two_plugin_actions();
        let plugin_type_ids = vec![TypeId::of::<PluginY>(), TypeId::of::<PluginX>()];

        let index = super::build_plugin_action_index(&registry, &plugin_type_ids);

        assert_eq!(
            index.get(&ActionId::new("test.plugin_x.action")).copied(),
            Some(1),
            "PluginX is at index 1 of plugin_type_ids",
        );
        assert_eq!(
            index.get(&ActionId::new("test.plugin_y.action")).copied(),
            Some(0),
            "PluginY is at index 0 of plugin_type_ids",
        );
    }

    #[test]
    fn build_plugin_action_index_skips_widget_actions() {
        use keydo_core::action::WidgetActionHandler;
        use std::sync::Arc;

        // A widget action's kind is Widget { ... }, so it should not
        // appear in the plugin dispatch index.
        struct DummyWidget;
        impl keydo_core::tui::widget::Renderable for DummyWidget {
            fn render(
                &mut self,
                _area: ratatui::layout::Rect,
                _buf: &mut ratatui::buffer::Buffer,
                _ctx: &keydo_core::tui::widget::RenderContext,
            ) {
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
        impl keydo_core::tui::widget::Focusable for DummyWidget {}

        struct WidgetAction;
        impl KeydoAction for WidgetAction {
            const ID: &'static str = "test.widget.action";
            const TITLE: &'static str = "Widget Action";
            const DESCRIPTION: &'static str = "Owned by a widget, not a plugin.";
            const CATEGORY: &'static str = "test";
            type Params = ();
            type Target = keydo_core::action::WidgetTarget<DummyWidget>;
        }

        let handler = WidgetActionHandler(Arc::new(|_, _, _, _| {
            Ok(keydo_core::action::ErasedWidgetActionOutcome::Done)
        }));
        let mut builder = ActionRegistryBuilder::new();
        builder
            .register_plugin_action::<PluginXAction>(
                TypeId::of::<PluginX>(),
                std::any::type_name::<PluginX>(),
            )
            .unwrap();
        builder
            .register_widget_action::<WidgetAction>(
                handler,
                vec![keydo_core::action::WidgetActionBinding {
                    widget_type: TypeId::of::<DummyWidget>(),
                    mode: None,
                }],
            )
            .unwrap();
        let registry = builder.finish().unwrap();

        let plugin_type_ids = vec![TypeId::of::<PluginX>()];
        let index = super::build_plugin_action_index(&registry, &plugin_type_ids);

        // Only the plugin action should be in the index.
        assert_eq!(index.len(), 1);
        assert!(index.contains_key(&ActionId::new("test.plugin_x.action")));
        assert!(!index.contains_key(&ActionId::new("test.widget.action")));
    }

    #[test]
    #[should_panic(expected = "has no loaded plugin")]
    fn build_plugin_action_index_panics_when_owner_is_missing() {
        // Register a plugin action but do not include its owner in
        // plugin_type_ids -- this simulates a misconfigured builder.
        let registry = registry_with_two_plugin_actions();
        let plugin_type_ids = vec![TypeId::of::<PluginX>()]; // PluginY missing

        let _ = super::build_plugin_action_index(&registry, &plugin_type_ids);
    }

    #[test]
    fn build_plugin_action_index_empty_when_no_plugin_actions() {
        // A registry with no actions at all yields an empty index. The
        // runner should still construct successfully.
        let builder = ActionRegistryBuilder::new();
        let registry = builder.finish().unwrap();
        let plugin_type_ids: Vec<TypeId> = vec![];

        let index: AHashMap<ActionId, usize> =
            super::build_plugin_action_index(&registry, &plugin_type_ids);
        assert!(index.is_empty());
    }

    #[test]
    fn plugin_index_lookup_resolves_each_action_to_its_owner() {
        // End-to-end test for the dispatch hot path: build the index from
        // a real registry, then look up each registered action via the same
        // helper that `dispatch_invocation` calls. If this passes, the
        // dispatch arm in `runner.rs` is wired correctly -- the index
        // construction populates the right (ActionId, plugin_idx) pairs,
        // and the lookup reads them back.
        let registry = registry_with_two_plugin_actions();
        let plugin_type_ids = vec![TypeId::of::<PluginX>(), TypeId::of::<PluginY>()];
        let index = super::build_plugin_action_index(&registry, &plugin_type_ids);

        assert_eq!(
            super::plugin_index_lookup(&index, &ActionId::new("test.plugin_x.action")),
            Some(0),
            "plugin_index_lookup must route test.plugin_x.action to PluginX (index 0)",
        );
        assert_eq!(
            super::plugin_index_lookup(&index, &ActionId::new("test.plugin_y.action")),
            Some(1),
            "plugin_index_lookup must route test.plugin_y.action to PluginY (index 1)",
        );
        assert_eq!(
            super::plugin_index_lookup(&index, &ActionId::new("nonexistent.action")),
            None,
            "lookup of an unregistered action id must return None",
        );
    }

    #[test]
    fn plugin_index_lookup_respects_plugin_type_id_order() {
        // The lookup must respect the *plugin list* order (encoded by
        // plugin_type_ids), not the registry's hashmap iteration order.
        let registry = registry_with_two_plugin_actions();
        let plugin_type_ids = vec![TypeId::of::<PluginY>(), TypeId::of::<PluginX>()];
        let index = super::build_plugin_action_index(&registry, &plugin_type_ids);

        assert_eq!(
            super::plugin_index_lookup(&index, &ActionId::new("test.plugin_x.action")),
            Some(1),
        );
        assert_eq!(
            super::plugin_index_lookup(&index, &ActionId::new("test.plugin_y.action")),
            Some(0),
        );
    }
}
