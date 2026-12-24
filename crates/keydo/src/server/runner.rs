use std::any::TypeId;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use crossterm::event::KeyEventKind;
use keydo_core::action::ActionId;
use keydo_core::action::invocation::ActionInvocation;
use keydo_core::action::registry::ActionKind;
use keydo_core::action::registry::WidgetDispatch;
use keydo_core::action::request::ActionRequest;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferBuilder;
use keydo_core::buffer::core::BufferBuilderError;
use keydo_core::buffer::disk::DiskCheck;
use keydo_core::buffer::events::BufferClosed;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::BufferEdited;
use keydo_core::buffer::events::BufferModifiedChanged;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::buffer::events::BufferSaved;
use keydo_core::buffer::events::ModifiedChange;
use keydo_core::buffer::save;
use keydo_core::config::GlobalConfig;
use keydo_core::context::CtxMut;
use keydo_core::context::EventCtx;
use keydo_core::context::Global;
use keydo_core::context::RuntimeEnv;
use keydo_core::context::WindowLookup;
use keydo_core::context::factory::CtxFactory;
use keydo_core::dispatch::Delayed;
use keydo_core::dispatch::DispatchBus;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use keydo_core::event::AnyEvent;
use keydo_core::keymap::BindingInvocation;
use keydo_core::keymap::KeyChord;
use keydo_core::live_config::LiveConfigWriter;
use keydo_core::mode::ModeId;
use keydo_core::multiplexer::ClientEnv;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginDispatchError;
use keydo_core::plugin::dispatcher::PluginRegistry;
use keydo_core::provider::AnyRequest;
use keydo_core::runtime::GlobalRuntimeError;
use keydo_core::server::ServerAction;
use keydo_core::settings::SettingChange;
use keydo_core::term::TerminalEvent;
use keydo_core::term::TerminalInputEvent;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::KeyOutcome;
use keydo_core::window::PendingKeysSnapshot;
use keydo_core::window::SETTLE_PASSES;
use keydo_core::window::Window;
use keydo_core::window::WindowClosed;
use keydo_core::window::WindowCommandError;
use keydo_core::window::WindowEventDispatchError;
use keydo_core::window::WindowId;
use keydo_core::window::WindowOp;
use keydo_core::window::WindowOpened;
use keydo_core::window::handle::ActiveWidget;
use keydo_server_common::BufferCellUpdate;
use keydo_server_common::ClientEvent;
use keydo_server_common::InitRequest;
use keydo_server_common::KeydoClientClient;
use keydo_server_common::RenderPayload;
use keydo_server_common::RenderResult;
use keydo_server_common::ServerResponse;
use parking_lot::Mutex;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio::time::sleep_until;
use tokio_serde::formats::MessagePack;

use crate::server::watch::BufferWatcher;

tokio::task_local! {
    /// The loop whose task this is, so what code on it dispatches is handled before the input.
    static ON_LOOP: LoopId;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoopId(u64);

impl LoopId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Snafu)]
enum RunnerError {
    #[snafu(display("Unknown window id {window_id}"))]
    UnknownWindow {
        window_id: WindowId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Action {action:?} is of a kind this runner cannot run"))]
    UnsupportedActionKind {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("A keybinding is of a kind this runner cannot run"))]
    UnsupportedBinding {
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

    #[snafu(display("Widget action {action:?} dispatched to an attachment"))]
    AttachmentDispatch {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("No attachment for invocation {action:?} to run on"))]
    MissingAttachmentForAction {
        action: ActionId,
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

    #[snafu(display("{source} ({})", action.as_str()))]
    PluginAction {
        action: ActionId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("{source} ({})", action.as_str()))]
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
        source: io::Error,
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

    #[snafu(display("Could not run `{}`: {source}", action.as_str()))]
    Reconfigure {
        action: ActionId,
        #[snafu(source(from(GlobalRuntimeError, Box::new)))]
        source: Box<GlobalRuntimeError>,
        #[snafu(implicit)]
        location: Location,
    },
}

pub enum ServerMsg {
    /// Stop after handling the inputs queued before the last disconnect.
    Shutdown,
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
    Dispatch {
        message: DispatchMessage,
    },
    /// What the file watcher found on disk for a buffer, to act on here on the main loop.
    Disk {
        buffer_id: BufferId,
        check: DiskCheck,
    },
    /// A timer's event that has come due, handled unless its timer was cancelled since.
    TimerDue {
        delayed: Delayed,
    },
}

/// The runtime's windows, by id.
#[derive(Default)]
pub struct Windows(AHashMap<WindowId, WindowState>);

impl WindowLookup for Windows {
    fn window(&self, window_id: WindowId) -> Option<&Window> {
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

    fn remove(&mut self, window_id: &WindowId) -> Option<WindowState> {
        self.0.remove(window_id)
    }

    fn ids(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.0.keys().copied()
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = (WindowId, &mut WindowState)> {
        self.0.iter_mut().map(|(id, state)| (*id, state))
    }
}

pub struct WindowState {
    pub window: Window,
    pub client: KeydoClientClient,
    pub last_buffer: Option<ratatui::buffer::Buffer>,
}

pub struct ServerRunner {
    env: RuntimeEnv,
    live_config: LiveConfigWriter,
    plugins: PluginRegistry,
    windows: Windows,
    dispatch_sink: Arc<RunnerDispatchSink>,
    shutting_down: bool,
    splash_factory: Option<crate::SplashFactory>,
    /// Windows a handler wrote into, to settle and repaint.
    written_to: HashSet<WindowId>,
    /// Unregistered actions a plugin sent, each logged the first time only.
    unknown_sent: HashSet<ActionId>,
    /// Windows settled since they were written into, still to repaint.
    settled: HashSet<WindowId>,
    /// Edits drained from their buffers and followed, not yet dispatched as `BufferEdited`.
    unannounced: Vec<BufferEdit>,
    buffer_watcher: BufferWatcher,
}

impl ServerRunner {
    const MAX_BATCH: usize = 256;
    /// Dispatched messages handled between two paints, so a burst of reactions still draws.
    const PAINT_EVERY: usize = 256;
    /// How many sends deep a chain goes from a queued message before it gives way to the input.
    const MAX_DEPTH: usize = 1024;

    /// The standard path is [`crate::KeydoBuilder::build`], which validates
    /// that every plugin action has a loaded owner before constructing the
    /// [`PluginRegistry`] passed in here.
    pub fn new(
        env: RuntimeEnv,
        live_config: LiveConfigWriter,
        plugins: PluginRegistry,
        tx: mpsc::UnboundedSender<ServerMsg>,
        splash_factory: Option<crate::SplashFactory>,
    ) -> io::Result<Self> {
        let buffer_watcher =
            BufferWatcher::new(env.watcher().clone(), Arc::clone(env.buffers()), tx.clone())?;
        let dispatch_sink = Arc::new(RunnerDispatchSink::new(tx));
        Ok(Self {
            env,
            live_config,
            plugins,
            windows: Windows::default(),
            written_to: HashSet::new(),
            unknown_sent: HashSet::new(),
            settled: HashSet::new(),
            unannounced: Vec::new(),
            buffer_watcher,
            dispatch_sink,
            shutting_down: false,
            splash_factory,
        })
    }

    /// Handles messages for as long as the server runs; everything sent from this task is
    /// handled before the next message that was queued.
    pub async fn run(self, rx: mpsc::UnboundedReceiver<ServerMsg>) {
        ON_LOOP.scope(self.dispatch_sink.loop_id, self.run_on_loop(rx)).await;
    }

    async fn run_on_loop(mut self, mut rx: mpsc::UnboundedReceiver<ServerMsg>) {
        loop {
            let mut batch = VecDeque::with_capacity(Self::MAX_BATCH);
            // What the loop sent is still to be handled, so the channel is read without waiting.
            if self.dispatch_sink.has_unhandled() {
                tokio::task::yield_now().await;
            } else {
                let Some(first) = rx.recv().await else { break };
                batch.push_back(first);
            }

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

            self.run_batch(batch).await;

            if disconnected || self.shutting_down {
                break;
            }
        }
        save::write_before_exit(self.env.buffers());
    }

    /// Handles `batch`, each message with everything it leads to before the next, then paints.
    async fn run_batch(&mut self, mut batch: VecDeque<ServerMsg>) {
        let mut render_windows = HashSet::new();
        let mut since_paint = 0;
        let mut give_way_at = Self::MAX_DEPTH;
        let mut gave_way = false;
        loop {
            match self.dispatch_sink.next(give_way_at) {
                Next::Sent(Sent { depth, message }) => {
                    since_paint += 1;
                    let msg = ServerMsg::Dispatch { message };
                    self.handle_at(depth, msg, &mut batch, &mut render_windows).await;
                }
                Next::Nothing => {
                    let Some(msg) = batch.pop_front() else { break };
                    self.handle_at(0, msg, &mut batch, &mut render_windows).await;
                }
                Next::TooDeep(depth) => {
                    // Nothing queued to give way to again, so the channel is read first.
                    if gave_way && batch.is_empty() {
                        break;
                    }
                    gave_way = true;
                    tracing::error!(
                        depth,
                        "sends still coming; a waiting action and the queued input go first"
                    );
                    if let Some(Sent { depth, message }) = self.dispatch_sink.starved_action() {
                        let msg = ServerMsg::Dispatch { message };
                        self.handle_at(depth, msg, &mut batch, &mut render_windows).await;
                    }
                    if let Some(msg) = batch.pop_front() {
                        self.handle_at(0, msg, &mut batch, &mut render_windows).await;
                    }
                    give_way_at = depth + Self::MAX_DEPTH;
                }
            }
            if since_paint >= Self::PAINT_EVERY {
                since_paint = 0;
                self.paint(&mut render_windows).await;
            }
        }
        self.paint(&mut render_windows).await;
    }

    /// Handles `msg`, `depth` sends from a queued message, and settles what it wrote into.
    async fn handle_at(
        &mut self,
        depth: usize,
        msg: ServerMsg,
        batch: &mut VecDeque<ServerMsg>,
        render_windows: &mut HashSet<WindowId>,
    ) {
        self.dispatch_sink.handling(depth);
        self.handle_message(msg, batch, render_windows).await;
        render_windows.extend(self.settle_written());
    }

    /// Settles what was written into and repaints the open windows of `render_windows`.
    async fn paint(&mut self, render_windows: &mut HashSet<WindowId>) {
        render_windows.extend(self.settle_written());
        for window_id in std::mem::take(render_windows) {
            if !self.windows.contains_key(&window_id) {
                continue;
            }
            if let Err(err) = self.push_render(window_id).await {
                tracing::error!("Render error for window {window_id}: {err}");
            }
        }
    }

    async fn handle_message(
        &mut self,
        msg: ServerMsg,
        batch: &mut VecDeque<ServerMsg>,
        render_windows: &mut HashSet<WindowId>,
    ) {
        match msg {
            ServerMsg::Shutdown => self.shutting_down = true,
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
                    client_env,
                    origin_window_id,
                    starting_action_requests,
                } = request;
                let response = match self
                    .handle_init(width, height, callback_socket, client_env, origin_window_id)
                    .await
                {
                    Ok(window_id) => {
                        for request in starting_action_requests {
                            batch.push_back(ServerMsg::DispatchAction { window_id, request });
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
                let span = tracing::info_span!("server_client_event", window_id = window_id);
                let _guard = span.enter();
                if let Err(e) = self.handle_client_event(window_id, event) {
                    tracing::error!("Error handling client event {e:?}");
                }
                self.flush_buffer_events();
                if self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
            }
            ServerMsg::DispatchAction { window_id, request } => {
                let span = tracing::info_span!("server_action_request", window_id = window_id);
                let _guard = span.enter();
                let response = self.handle_action_request(window_id, request).await;
                self.flush_buffer_events();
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
            ServerMsg::Dispatch { message: DispatchMessage::Configure(change) } => {
                let span = tracing::info_span!("configure", action = change.action().as_str());
                let _guard = span.enter();
                match self.configure(&change) {
                    Ok(true) => render_windows.extend(self.windows.ids()),
                    Ok(false) => {}
                    Err(err) => {
                        tracing::warn!("Configure failed: {err}");
                        self.bus().dispatch_event::<UserNotification>(Notification::error(
                            err.to_string(),
                        ));
                    }
                }
            }
            ServerMsg::Dispatch { message: DispatchMessage::OnLoop(on_loop) } => {
                let _span = tracing::info_span!("on_loop", label = on_loop.label()).entered();
                self.windowless("work on the loop", |ctx, _| on_loop.run(ctx));
            }
            ServerMsg::Dispatch { message: DispatchMessage::Request(request) } => {
                self.serve(request);
            }
            ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                self.handle_event(&event, render_windows);
            }
            ServerMsg::Dispatch { message: DispatchMessage::Later(delayed) } => {
                self.schedule(delayed);
            }
            ServerMsg::TimerDue { delayed } => {
                if let Some(event) = delayed.into_event() {
                    self.handle_event(&event, render_windows);
                }
            }
            ServerMsg::Dispatch { message: DispatchMessage::Action { window_id, invocation } } => {
                let span = tracing::info_span!("window_action", window_id = window_id);
                let _guard = span.enter();
                let dispatch = self.bus();
                if let Err(err) = self.run_sent_action(window_id, &invocation, &dispatch) {
                    self.report_sent_action_error(window_id, &err);
                } else if self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
                self.flush_buffer_events();
            }
            ServerMsg::Dispatch {
                message: DispatchMessage::ServerAction { window_id, action },
            } => {
                let span = tracing::info_span!("window_server_action", window_id = window_id);
                let _guard = span.enter();
                if let Err(err) = self.handle_server_action(window_id, action).await {
                    tracing::error!("Dispatch error for window {window_id}: {err}");
                } else if self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
                self.flush_buffer_events();
            }
            ServerMsg::Disk { buffer_id, check } => self.settle_disk(buffer_id, check),
        }
    }

    /// Logs an action a plugin sent that failed; one never registered is logged once, not per send.
    fn report_sent_action_error(&mut self, window_id: WindowId, err: &RunnerError) {
        if let RunnerError::UnknownAction { action, .. } = err {
            if self.unknown_sent.insert(*action) {
                tracing::error!(
                    "A plugin sent `{}`, which is not registered: is the plugin that owns it \
                     added? Later sends of it fail without this message",
                    action.as_str()
                );
            }
            return;
        }
        tracing::error!("Dispatch error for window {window_id}: {err}");
    }

    fn handle_event(&mut self, event: &AnyEvent, render_windows: &mut HashSet<WindowId>) {
        match event.window() {
            Some(window_id) => {
                let span = tracing::info_span!("window_event", window_id = window_id);
                let _guard = span.enter();
                if self.deliver_addressed(window_id, event) {
                    render_windows.insert(window_id);
                }
            }
            None => {
                let span = tracing::info_span!("windowless_dispatch");
                let _guard = span.enter();
                if let Err(err) = self.handle_windowless_event(event) {
                    tracing::error!("Dispatch error: {err:#}");
                }
                // Any window could be showing what this was about.
                render_windows.extend(self.windows.ids());
            }
        }
        self.flush_buffer_events();
    }

    /// Hands `request` to the plugin that serves it, then follows what it did.
    fn serve(&mut self, request: AnyRequest) {
        self.windowless("a request", |ctx, plugins| {
            match plugins.plugin_mut_for_request(&request) {
                Some(plugin) => plugin.handle_request(request, ctx),
                None => tracing::error!("No plugin serves {request:?}; dropped it"),
            }
        });
    }

    /// Runs `run` with no window, then applies the ops it queued and follows its buffer events.
    fn windowless(
        &mut self,
        what: &str,
        run: impl FnOnce(&mut CtxMut<'_, Global>, &mut PluginRegistry),
    ) {
        let bus = self.bus();
        let factory = CtxFactory::new(&self.env, &bus, &self.windows);
        let plugins = &mut self.plugins;
        let ((), queued) = factory.windowless(|ctx| run(ctx, plugins));
        if let Err(err) = self.apply_queued_ops(queued) {
            tracing::error!("Applying the ops of {what} failed: {err:#}");
        }
        self.flush_buffer_events();
    }

    /// Queues `delayed` on the channel once it is due, behind whatever was sent before then.
    fn schedule(&self, delayed: Delayed) {
        let tx = self.dispatch_sink.tx.clone();
        tokio::spawn(async move {
            sleep_until(Instant::from_std(delayed.due())).await;
            if tx.send(ServerMsg::TimerDue { delayed }).is_err() {
                tracing::debug!("a timer came due after the run loop had gone");
            }
        });
    }

    async fn handle_init(
        &mut self,
        width: u16,
        height: u16,
        callback_socket: PathBuf,
        client_env: ClientEnv,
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
                self.dispatch_sink.clone(),
                origin_window_id,
                origin_active_widget,
                client_env,
                &self.env,
            )
        } else {
            let buffer =
                BufferBuilder::new().scratch("scratch").build().context(BuildBufferSnafu)?;
            let buffer_handle = self.env.buffers().insert(buffer);
            let buffer = self.env.buffers().get_from_handle(&buffer_handle);

            Window::new_with_active_buffer(
                width,
                height,
                buffer,
                buffer_handle,
                self.dispatch_sink.clone(),
                origin_window_id,
                origin_active_widget,
                client_env,
                &self.env,
            )
        };

        let window_id = window.id();
        self.windows.insert(window_id, WindowState { window, client, last_buffer: None });
        // The initial widget needs a settle even when nobody handles WindowOpened.
        self.written_to.insert(window_id);
        self.deliver_addressed(window_id, &AnyEvent::new_in::<WindowOpened>(window_id, ()));

        Ok(window_id)
    }

    /// After each unit of work rather than per frame: an action may move a cursor and
    /// change the mode in either order, and only once it returns is the pair
    /// consistent enough to settle against. A frame only draws, so what it shows is whatever
    /// the last settle left. What the settles queue is applied and the window settled again
    /// until they queue nothing, at most [`SETTLE_PASSES`] times.
    fn settle_widgets(&mut self, window_id: WindowId) {
        let quiet = (0..SETTLE_PASSES).any(|_| self.settle_once(window_id));
        if !quiet {
            tracing::warn!(window_id, "settles still writing after {SETTLE_PASSES} passes");
        }
        // What was written into it is settled now, so it is not settled again for that.
        if self.written_to.remove(&window_id) {
            self.settled.insert(window_id);
        }
    }

    /// Settles `window_id` once and applies what its settles queued; `true` if that was nothing.
    fn settle_once(&mut self, window_id: WindowId) -> bool {
        // A settle clamps against the current text, and anything it fires follows the edits.
        self.announce_edits();
        let dispatch = self.bus();
        // Out of the map so the factory's window lookup cannot alias it.
        let Some(mut window_state) = self.windows.remove(&window_id) else { return true };
        let ops = {
            let factory = CtxFactory::new(&self.env, &dispatch, &self.windows);
            window_state.window.settle_widgets(&factory)
        };
        self.windows.insert(window_id, window_state);
        let quiet = ops.is_empty();
        self.apply_queued_ops(ops).ok();
        quiet
    }

    /// Settles and announces until no window is left written into, returning the windows to
    /// repaint.
    fn settle_written(&mut self) -> HashSet<WindowId> {
        for _ in 0..SETTLE_PASSES {
            let written_to: Vec<WindowId> = self.written_to.drain().collect();
            if written_to.is_empty() {
                break;
            }
            for window_id in written_to {
                self.settle_widgets(window_id);
                self.settled.insert(window_id);
            }
            self.flush_buffer_events();
        }
        let unsettled: Vec<WindowId> = self.written_to.drain().collect();
        if !unsettled.is_empty() {
            tracing::warn!(windows = ?unsettled, "settles still writing across windows");
            self.settled.extend(unsettled);
        }
        let mut repaint = std::mem::take(&mut self.settled);
        repaint.retain(|window_id| self.windows.contains_key(window_id));
        repaint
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
        let invocation = match request.resolve(self.env.actions()) {
            Ok(invocation) => invocation,
            Err(err) => return self.reject_action_request(err.to_string()),
        };
        let Some(invocation) = invocation else {
            return self.reject_action_request(
                "Command line was empty (expected an action id)".to_string(),
            );
        };

        let dispatch = self.bus();
        match self.run_sent_action(window_id, &invocation, &dispatch) {
            Ok(()) => ServerResponse::Ok(()),
            Err(err) => ServerResponse::Err(err.to_string()),
        }
    }

    fn reject_action_request(&self, message: String) -> ServerResponse<()> {
        self.notify_error(format!("Action failed: {message}"));
        ServerResponse::Err(message)
    }

    /// Runs an action that no key fired. A count typed so far is its own; that of an action waiting
    /// for a key is not.
    fn run_sent_action(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let count = self.windows.get(&window_id).map(|state| state.window.typed_count());
        self.with_keys_in_flight(window_id, count.unwrap_or_default(), |runner| {
            runner.run_action_invocation(window_id, invocation, dispatch)
        })
    }

    /// Run an action invocation, surfacing failures to the user.
    fn run_action_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        if !self.windows.contains_key(&window_id) {
            tracing::debug!(
                window_id,
                action = invocation.action().as_str(),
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
        let dispatch = self.bus();
        if let CrosstermEvent::FocusGained = term_event {
            self.buffer_watcher.sweep();
        }
        let active = match term_event {
            CrosstermEvent::FocusGained => Some(true),
            CrosstermEvent::FocusLost => Some(false),
            _ => None,
        };
        if let Some(active) = active
            && let Some(state) = self.windows.get_mut(&window_id)
        {
            state.window.set_active(active);
        }
        if let CrosstermEvent::Resize(width, height) = term_event {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            window_state.window.set_size(width, height);
            self.process_event(
                window_id,
                &AnyEvent::new_in::<TerminalEvent>(
                    window_id,
                    TerminalInputEvent { window_id, input: term_event },
                ),
                &dispatch,
            )?;
            return Ok(());
        }

        let pressed = match term_event {
            CrosstermEvent::Key(key) if key.kind != KeyEventKind::Release => Some(key),
            _ => None,
        };
        let Some(key) = pressed else {
            self.process_event(
                window_id,
                &AnyEvent::new_in::<TerminalEvent>(
                    window_id,
                    TerminalInputEvent { window_id, input: term_event },
                ),
                &dispatch,
            )?;
            return Ok(());
        };
        let chord = KeyChord::from_crossterm(&key);

        let claiming =
            self.windows.get(&window_id).and_then(|state| state.window.claiming_action());
        if let Some(action) = claiming {
            match chord {
                Some(chord) => self.run_active_claim(window_id, action, chord, &dispatch)?,
                None => self.process_event(
                    window_id,
                    &AnyEvent::new_in::<TerminalEvent>(
                        window_id,
                        TerminalInputEvent { window_id, input: term_event },
                    ),
                    &dispatch,
                )?,
            }
            return Ok(());
        }

        let outcomes = {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            let active = window_state.window.focused_widget();
            let mode = active.mode();
            let counts = mode.counts();
            let trie = window_state.window.keymap(self.env.keymaps());
            window_state.window.on_key(chord, term_event, &trie, mode, counts)
        };

        for outcome in outcomes {
            let result = match outcome {
                KeyOutcome::Replay(event) => self.process_event(
                    window_id,
                    &AnyEvent::new_in::<TerminalEvent>(
                        window_id,
                        TerminalInputEvent { window_id, input: event },
                    ),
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

    /// Runs `run` with `keys` reported as `window_id`'s pending keys.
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
                let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
                let window_state =
                    self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;
                // Inline keybinds run against the full window (nothing detached).
                let (result, ops) = factory.in_window(&window_state.window, |ctx| {
                    handler(ctx).context(InlineKeybindingSnafu)
                });
                self.apply_queued_ops(ops).ok();
                self.settle_widgets(window_id);
                result
            }
            _ => UnsupportedBindingSnafu.fail(),
        }
    }

    fn process_event(
        &mut self,
        window_id: WindowId,
        event: &AnyEvent,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let result = self.deliver_event(window_id, event, dispatch);
        self.settle_widgets(window_id);
        result.map(|_| ())
    }

    /// Delivers an event to the window it is addressed to; true when that window needs a repaint.
    fn deliver_addressed(&mut self, window_id: WindowId, event: &AnyEvent) -> bool {
        // Sent while the window was open and handled after it closed: nothing is left to tell.
        if !self.windows.contains_key(&window_id) {
            tracing::debug!(window_id, event = event.name(), "event for a closed window");
            return false;
        }
        let dispatch = self.bus();
        let delivered = self.deliver_event(window_id, event, &dispatch);
        // A window no widget took the event in and no handler wrote into is left as it was.
        let touched = !matches!(delivered, Ok(false)) || self.written_to.contains(&window_id);
        if touched {
            self.settle_widgets(window_id);
        }
        match delivered {
            Ok(_) => touched && self.windows.contains_key(&window_id),
            Err(err) => {
                tracing::error!("Dispatch error for window {window_id}: {err}");
                false
            }
        }
    }

    /// Runs plugins' handlers and then the window's widgets; `Ok(true)` when a widget took it.
    fn deliver_event(
        &mut self,
        window_id: WindowId,
        event: &AnyEvent,
        dispatch: &DispatchBus,
    ) -> Result<bool, RunnerError> {
        let window_state =
            self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;

        // Plugin event handlers run against the full window (nothing detached).
        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
        let plugins = &mut self.plugins;
        let (plugin_event_result, ops) = factory.in_window(&window_state.window, |ctx| {
            for plugin in plugins.plugins_mut().iter_mut() {
                let ctx = EventCtx::InWindow(&mut *ctx);
                if let Err(err) =
                    plugin.handle_event(event.event_type(), event.erased_payload(), ctx)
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
        });
        self.apply_queued_ops(ops).ok();
        plugin_event_result?;
        // A widget is placed and run against text its window's editor has followed.
        self.follow_edits();

        // Held aside for the call: a widget of it is detached while it runs.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
        let (dispatched, ops) = window_state.window.dispatch_widget_event(event, &factory);
        self.windows.insert(window_id, window_state);
        self.apply_queued_ops(ops).ok();
        dispatched.context(WidgetEventSnafu)
    }

    fn resolve_dispatch_target(
        window: &Window,
        dispatch: WidgetDispatch,
        action: ActionId,
    ) -> Result<ActiveWidget, RunnerError> {
        Ok(match dispatch {
            WidgetDispatch::Focused => window.focused_widget(),
            WidgetDispatch::Main => {
                let id = window.main_focus_id();
                window.active_widget(id)
            }
            WidgetDispatch::FocusStackMostRecent => window.focus_stack_most_recent(),
            WidgetDispatch::Widget(id) => window
                .active_widget_optional(id)
                .context(MissingWidgetForActionSnafu { action, widget_id: id.widget_id() })?,
            WidgetDispatch::Attachment(_) => return AttachmentDispatchSnafu { action }.fail(),
        })
    }

    fn dispatch_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        // Held aside for the call: a widget action detaches a widget of this window.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let mut queued = Vec::new();
        let outcome = self.run_invocation(&mut window_state, invocation, dispatch, &mut queued);
        self.windows.insert(window_id, window_state);
        let applied = self.apply_queued_ops(queued).context(WindowCommandsSnafu);
        outcome.and(applied)
    }

    /// Runs `invocation` against a taken-out window, filling `queued` on the error path too.
    fn run_invocation(
        &mut self,
        window_state: &mut WindowState,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
        queued: &mut Vec<(WindowId, WindowOp)>,
    ) -> Result<(), RunnerError> {
        let registered = self
            .env
            .actions()
            .get(&invocation.action())
            .context(UnknownActionSnafu { action: invocation.action() })?;

        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);

        let payload = invocation.params().evaluate();

        ensure!(
            payload.as_ref().type_id() == registered.params_type(),
            PayloadTypeMismatchSnafu {
                action: invocation.action(),
                expected: registered.params_type(),
                actual: payload.as_ref().type_id(),
            }
        );

        match &registered.kind {
            ActionKind::Plugin { .. } => {
                // Resolved before the context opens: nothing has been queued yet,
                // so failing here has nothing to apply.
                let plugin =
                    self.plugins.plugin_mut_for_action(invocation.action()).ok_or_else(|| {
                        RunnerError::PluginAction {
                            action: invocation.action(),
                            source: anyhow::anyhow!("No plugin registered for action"),
                            location: location!(),
                        }
                    })?;

                // Plugin action handlers run against the full window.
                let (handle_result, ops) = factory.in_window(&window_state.window, |ctx| {
                    plugin.handle_action(&invocation.action(), payload.as_ref(), ctx).map_err(
                        |err| match err {
                            PluginDispatchError::ActionHandlerFailed { source, .. } => {
                                RunnerError::PluginAction {
                                    action: invocation.action(),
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
            ActionKind::Widget(handlers) => {
                let widget_dispatch = invocation
                    .dispatch()
                    .or(registered.default_dispatch())
                    .context(MissingDispatchSnafu { action: invocation.action() })?;
                let target = Self::resolve_dispatch_target(
                    &window_state.window,
                    widget_dispatch,
                    invocation.action(),
                )?;

                let handler = handlers.handler(target.widget_type(), target.mode()).context(
                    WidgetActionWrongContextSnafu {
                        action: invocation.action(),
                        mode: target.mode(),
                        widget_type: target.widget_type(),
                    },
                )?;

                let dispatched =
                    factory.with_focus_widget(&mut window_state.window, target.id(), |widget| {
                        handler.call(widget, payload.as_ref())
                    });
                let Some((result, ops)) = dispatched else {
                    return MissingWidgetForActionSnafu {
                        action: invocation.action(),
                        widget_id: target.id(),
                    }
                    .fail();
                };

                queued.extend(ops);
                let claim = result.context(WidgetActionSnafu { action: invocation.action() })?;

                if let Some(claim) = claim {
                    window_state.window.claim_key(target.id(), invocation.action(), claim);
                }

                Ok(())
            }
            ActionKind::Attachment { handler, attachment_type } => {
                let widget_dispatch = invocation
                    .dispatch()
                    .or(registered.default_dispatch())
                    .context(MissingDispatchSnafu { action: invocation.action() })?;
                let id = match widget_dispatch {
                    WidgetDispatch::Attachment(id) => id,
                    other => {
                        let host = Self::resolve_dispatch_target(
                            &window_state.window,
                            other,
                            invocation.action(),
                        )?;
                        window_state
                            .window
                            .newest_live_attachment(host.id(), *attachment_type)
                            .context(MissingAttachmentForActionSnafu {
                                action: invocation.action(),
                            })?
                    }
                };

                let dispatched = factory.with_attachment(
                    &mut window_state.window,
                    id,
                    *attachment_type,
                    |attachment, widget| handler.call(attachment, widget, payload.as_ref()),
                );
                let Some((result, ops)) = dispatched else {
                    // A key bound to an attachment that an earlier action of the same key took off.
                    tracing::debug!(action = invocation.action().as_str(), "attachment gone");
                    return Ok(());
                };

                queued.extend(ops);
                result.context(WidgetActionSnafu { action: invocation.action() })?;

                Ok(())
            }
            _ => UnsupportedActionKindSnafu { action: invocation.action() }.fail(),
        }
    }

    /// Hands `chord` to `action`, which waits for it, surfacing failures to the user.
    fn run_active_claim(
        &mut self,
        window_id: WindowId,
        action: ActionId,
        chord: KeyChord,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let (result, ops) = CtxFactory::new(&self.env, dispatch, &self.windows)
            .feed_claim(&mut window_state.window, chord);
        self.windows.insert(window_id, window_state);
        let applied = self.apply_queued_ops(ops).context(WindowCommandsSnafu);
        self.settle_widgets(window_id);
        let result = result.context(WidgetActionSnafu { action }).and(applied);
        if let Err(err) = &result {
            self.notify_error(format!("Action failed: {err}"));
        }
        result
    }

    /// Delivers an event that named no window to every window's widgets, and once to plugins.
    fn handle_windowless_event(&mut self, event: &AnyEvent) -> Result<(), RunnerError> {
        tracing::info!("Dispatching event: {}", event.name());

        let bus = self.bus();
        let factory = CtxFactory::new(&self.env, &bus, &self.windows);
        let plugins = &mut self.plugins;
        let (failure, queued) = factory.windowless(|ctx| {
            let mut failure = None;
            for plugin in plugins.plugins_mut().iter_mut() {
                let ctx = EventCtx::Global(&mut *ctx);
                if let Err(err) =
                    plugin.handle_event(event.event_type(), event.erased_payload(), ctx)
                {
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

            failure
        });
        // Writes a handler queued against a named window, now that nothing borrows the map.
        self.apply_queued_ops(queued).ok();
        // A widget is placed and run against text its window's editor has followed.
        self.follow_edits();

        let window_ids: Vec<WindowId> = self.windows.ids().collect();
        for window_id in window_ids {
            let dispatch = self.bus();
            // Held aside for the call: the widget being dispatched to is detached from it.
            let Some(mut window_state) = self.windows.remove(&window_id) else { continue };
            let factory = CtxFactory::new(&self.env, &dispatch, &self.windows);
            let (dispatched, ops) = window_state.window.dispatch_widget_event(event, &factory);
            self.windows.insert(window_id, window_state);
            self.apply_queued_ops(ops).ok();
            if let Err(err) = dispatched {
                tracing::error!("Widget event dispatch failed in window {window_id}: {err}");
            }
            self.settle_widgets(window_id);
        }

        failure.map_or(Ok(()), Err)
    }

    /// Applies what a handler queued, grouped by window; writes for a closed window are dropped.
    fn apply_queued_ops(
        &mut self,
        ops: Vec<(WindowId, WindowOp)>,
    ) -> Result<(), WindowCommandError> {
        if ops.is_empty() {
            return Ok(());
        }
        let mut failure = None;
        for (window_id, ops) in group_by_window(ops) {
            let Some(window_state) = self.windows.get_mut(&window_id) else {
                tracing::debug!(window_id, "queued writes dropped: window gone");
                continue;
            };
            match window_state.window.apply_window_ops(ops, &self.env) {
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

    /// Stores the config `change` makes with the runtime it needs, returning whether it changed.
    fn configure(&mut self, change: &SettingChange) -> Result<bool, RunnerError> {
        let current = self.env.live_config().load();
        let mut config = GlobalConfig::clone(&current.config);
        if !change.apply(&mut config) {
            return Ok(false);
        }
        let runtime = if config.theme == current.config.theme {
            Arc::clone(&current.runtime)
        } else {
            let runtime = current.runtime.with_theme(&config.theme);
            Arc::new(runtime.context(ReconfigureSnafu { action: change.action() })?)
        };
        self.live_config.store(Arc::new(config), runtime);
        // Widgets derive state from the config and runtime, so each settles against the new ones.
        let windows: Vec<WindowId> = self.windows.ids().collect();
        for window_id in windows {
            self.settle_widgets(window_id);
        }
        Ok(true)
    }

    /// A handle for getting messages back onto this loop.
    fn bus(&self) -> DispatchBus {
        DispatchBus::new(self.dispatch_sink.clone())
    }

    /// Acts on what the file watcher found for a buffer, and follows any reload it made.
    fn settle_disk(&mut self, buffer_id: BufferId, check: DiskCheck) {
        let bus = self.bus();
        let configured = self.env.live_config().load();
        let loader = configured.runtime.languages();
        self.buffer_watcher.settle(buffer_id, check, self.env.buffers(), loader, &bus);
        self.flush_buffer_events();
    }

    /// Drops a window and announces it once; a window already removed is not announced again.
    fn close_window(&mut self, window_id: WindowId) {
        let Some(mut closed) = self.windows.remove(&window_id) else { return };
        closed.window.record_leaving(&self.env);
        closed.window.detach_all();
        let ops = {
            let dispatch = self.bus();
            let factory = CtxFactory::new(&self.env, &dispatch, &self.windows);
            closed.window.run_detached(&factory)
        };
        self.apply_queued_ops(ops).ok();
        self.bus().dispatch_event::<WindowClosed>(window_id);
        self.flush_buffer_events();
    }

    /// Drains every buffer's new edits and moves each other editor showing it through them.
    fn follow_edits(&mut self) {
        for buffer in self.env.buffers().values() {
            let edits = buffer.write().take_pending_edits();
            for (window_id, state) in self.windows.iter_mut() {
                if state.window.follow_edits(&edits) {
                    self.written_to.insert(window_id);
                }
            }
            self.unannounced.extend(edits);
        }
    }

    /// Follows the buffers' new edits and dispatches them.
    fn announce_edits(&mut self) {
        self.follow_edits();
        let bus = self.bus();
        for edit in self.unannounced.drain(..) {
            bus.dispatch_event::<BufferEdited>(edit);
        }
    }

    /// Follows what the buffers have done since the last drain, dispatches it, and watches the
    /// files they now hold.
    fn flush_buffer_events(&mut self) {
        self.announce_edits();
        let bus = self.bus();
        for buffer in self.env.buffers().values() {
            let mut buffer = buffer.write();
            if let Some(modified) = buffer.take_modified_change() {
                bus.dispatch_event::<BufferModifiedChanged>(ModifiedChange::new(
                    buffer.id(),
                    modified,
                ));
            }
        }
        for retarget in self.env.buffers().take_retargeted() {
            for (_, state) in self.windows.iter_mut() {
                state.window.follow_retarget(&retarget, &self.env);
            }
            bus.dispatch_event::<BufferRetargeted>(retarget);
        }
        for saved in self.env.buffers().take_saved() {
            bus.dispatch_event::<BufferSaved>(saved);
        }
        for buffer_id in self.env.buffers().take_closed() {
            bus.dispatch_event::<BufferClosed>(buffer_id);
        }
        self.buffer_watcher.follow(self.env.buffers());
    }

    /// Every window shows notifications.
    fn notify(&self, notification: Notification) {
        self.bus().dispatch_event::<UserNotification>(notification);
    }

    fn notify_error(&self, message: impl Into<String>) {
        self.notify(Notification::error(message));
    }

    /// Draws `window_id` as it stands; whatever it shows was settled after the last handler.
    fn do_render(
        &mut self,
        window_id: WindowId,
    ) -> Result<(ratatui::buffer::Buffer, Option<keydo_core::window::CursorRenderInfo>), RunnerError>
    {
        // Out of the map so the factory's window lookup cannot alias it.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let mut buffer = ratatui::buffer::Buffer::empty(window_state.window.full());
        let dispatch = self.bus();
        let factory = CtxFactory::new(&self.env, &dispatch, &self.windows);
        let cursor = factory.draw(&mut window_state.window, &mut buffer).cursor().cloned();
        self.windows.insert(window_id, window_state);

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
                // A second close for a window already gone is a benign race.
                let Some(window_state) = self.windows.get(&window_id) else {
                    tracing::debug!(window_id, "close dropped: window gone");
                    return Ok(());
                };
                let client = window_state.client.clone();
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

/// Groups queued writes by window, in the order the windows were first written to.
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

/// A message the loop sent, and how many sends it is from a queued message.
struct Sent {
    depth: usize,
    message: DispatchMessage,
}

/// What the loop is to handle next of what it sent.
enum Next {
    Sent(Sent),
    /// The next is this many sends deep, at or past the depth to give way at.
    TooDeep(usize),
    Nothing,
}

/// What the loop sent and has not handled.
#[derive(Default)]
struct Unhandled {
    /// How many sends from a queued message the message being handled is.
    depth: usize,
    /// Oldest first, and all of them before any action.
    events: VecDeque<Sent>,
    /// Front first, each with everything it leads to before the one behind it.
    actions: VecDeque<Sent>,
    /// Sent since an action was last taken, and due ahead of `actions`, oldest first.
    newest_actions: Vec<Sent>,
}

impl Unhandled {
    fn send(&mut self, message: DispatchMessage) {
        let sent = Sent { depth: self.depth + 1, message };
        match sent.message {
            DispatchMessage::Event(_)
            | DispatchMessage::Redraw
            | DispatchMessage::Later(_)
            | DispatchMessage::OnLoop(_)
            | DispatchMessage::Request(_) => {
                self.events.push_back(sent);
            }
            DispatchMessage::Action { .. }
            | DispatchMessage::ServerAction { .. }
            | DispatchMessage::Configure(_) => self.newest_actions.push(sent),
        }
    }

    fn next(&mut self, give_way_at: usize) -> Next {
        let queue = if self.events.is_empty() {
            self.queue_newest_actions();
            &mut self.actions
        } else {
            &mut self.events
        };
        match queue.front() {
            None => Next::Nothing,
            Some(sent) if sent.depth >= give_way_at => Next::TooDeep(sent.depth),
            Some(_) => queue.pop_front().map_or(Next::Nothing, Next::Sent),
        }
    }

    /// The next action, when events are what it is waiting behind.
    fn starved_action(&mut self) -> Option<Sent> {
        if self.events.is_empty() {
            return None;
        }
        self.queue_newest_actions();
        self.actions.pop_front()
    }

    fn queue_newest_actions(&mut self) {
        for sent in self.newest_actions.drain(..).rev() {
            self.actions.push_front(sent);
        }
    }

    fn is_empty(&self) -> bool {
        self.events.is_empty() && self.actions.is_empty() && self.newest_actions.is_empty()
    }
}

pub struct RunnerDispatchSink {
    tx: mpsc::UnboundedSender<ServerMsg>,
    loop_id: LoopId,
    /// What the runner's own task sent, handled before the next queued message.
    unhandled: Mutex<Unhandled>,
}

impl RunnerDispatchSink {
    pub fn new(tx: mpsc::UnboundedSender<ServerMsg>) -> Self {
        Self { tx, loop_id: LoopId::next(), unhandled: Mutex::default() }
    }

    /// Notes how deep the message about to be handled is, for what handling it sends.
    fn handling(&self, depth: usize) {
        self.unhandled.lock().depth = depth;
    }

    fn next(&self, give_way_at: usize) -> Next {
        self.unhandled.lock().next(give_way_at)
    }

    fn starved_action(&self) -> Option<Sent> {
        self.unhandled.lock().starved_action()
    }

    fn has_unhandled(&self) -> bool {
        !self.unhandled.lock().is_empty()
    }
}

impl DispatchSink for RunnerDispatchSink {
    fn dispatch(&self, message: DispatchMessage) {
        if ON_LOOP.try_with(|loop_id| *loop_id == self.loop_id).unwrap_or(false) {
            self.unhandled.lock().send(message);
        } else if self.tx.send(ServerMsg::Dispatch { message }).is_err() {
            tracing::debug!("Discarded a background message after the runner stopped");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::num::NonZeroUsize;
    use std::path::Path;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::thread;
    use std::time::Duration;
    use std::time::SystemTime;

    use crossterm::event::KeyEvent;
    use keydo_core::action::Action;
    use keydo_core::action::WidgetActionIn;
    use keydo_core::action::WidgetActionOutcome;
    use keydo_core::action::WidgetTarget;
    use keydo_core::action::registry::ActionRegistry;
    use keydo_core::action::registry::ActionRegistryBuilder;
    use keydo_core::attachment::Attachment;
    use keydo_core::attachment::AttachmentFlow;
    use keydo_core::attachment::AttachmentHandle;
    use keydo_core::attachment::AttachmentTarget;
    use keydo_core::attachment::Lifetime;
    use keydo_core::buffer::core::BufferBuilder;
    use keydo_core::buffer::core::BufferSource;
    use keydo_core::buffer::core::FileLoad;
    use keydo_core::buffer::disk::Basis;
    use keydo_core::buffer::disk::DiskChange;
    use keydo_core::buffer::disk::FileStamp;
    use keydo_core::buffer::disk::check_disk;
    use keydo_core::buffer::events::BufferRefreshed;
    use keydo_core::buffer::events::Retarget;
    use keydo_core::buffer::save::AfterSave;
    use keydo_core::buffer::shared::SharedBuffer;
    use keydo_core::buffer::store::BufferHandle;
    use keydo_core::buffer::store::canonical;
    use keydo_core::catalog::Catalogs;
    use keydo_core::command::CommandExt;
    use keydo_core::config::EditorConfig;
    use keydo_core::context::Ctx;
    use keydo_core::context::CtxMut;
    use keydo_core::context::Global;
    use keydo_core::context::InWindow;
    use keydo_core::context::Of;
    use keydo_core::context::RuntimeParts;
    use keydo_core::dispatch::Timer;
    use keydo_core::event::Event;
    use keydo_core::format::FormatReply;
    use keydo_core::format::FormatRequest;
    use keydo_core::format::Formatter;
    use keydo_core::keymap::Binding;
    use keydo_core::keymap::KeyScope;
    use keydo_core::keymap::KeySequence;
    use keydo_core::keymap::KeymapMatch;
    use keydo_core::keymap::KeymapRegistry;
    use keydo_core::keymap::KeymapTrie;
    use keydo_core::keymap::LayerId;
    use keydo_core::keymap::ParamsSource;
    use keydo_core::live_config::LiveConfig;
    use keydo_core::mode::Mode;
    use keydo_core::multiplexer::LaunchMode;
    use keydo_core::plugin::Plugin;
    use keydo_core::plugin::registrar::PluginRegistrar;
    use keydo_core::plugin::wrapper::PluginWrapper;
    use keydo_core::plugin::wrapper::RunnablePlugin;
    use keydo_core::provider::Registry;
    use keydo_core::register_mode;
    use keydo_core::runtime::GlobalRuntime;
    use keydo_core::settings::SettingAction;
    use keydo_core::syntax::LanguageRegistry;
    use keydo_core::syntax::config::LanguageConfig;
    use keydo_core::term::KeyCode;
    use keydo_core::term::KeyModifiers;
    use keydo_core::term::TerminalInput;
    use keydo_core::test::runtime;
    use keydo_core::test::runtime::RecordingMultiplexer;
    use keydo_core::theme::NOCTIS_BORDO;
    use keydo_core::transaction::Transaction;
    use keydo_core::tui::widget::DockPosition;
    use keydo_core::tui::widget::DockedEntry;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Focus;
    use keydo_core::tui::widget::FocusEntry;
    use keydo_core::tui::widget::Focusable;
    use keydo_core::tui::widget::RenderOnly;
    use keydo_core::tui::widget::RenderOnlyEntry;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::tui::widget::editor::events::SelectionChanged;
    use keydo_core::window::WindowOp;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ropey::Rope;
    use tokio::net::UnixListener;

    use super::*;

    fn test_env() -> RuntimeEnv {
        runtime::env(EditorConfig::default())
    }

    /// A runner with no windows, and the channel its dispatches land on.
    fn test_runner() -> (ServerRunner, mpsc::UnboundedReceiver<ServerMsg>) {
        let (env, writer) = runtime::env_and_writer(EditorConfig::default());
        runner_on(env, writer)
    }

    fn runner_on(
        env: RuntimeEnv,
        writer: LiveConfigWriter,
    ) -> (ServerRunner, mpsc::UnboundedReceiver<ServerMsg>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let actions = ActionRegistryBuilder::new().finish().expect("action registry");
        let plugins =
            PluginRegistry::new(Vec::new(), &actions, &Registry::default()).expect("no plugins");
        (ServerRunner::new(env, writer, plugins, tx, None).expect("runner"), rx)
    }

    /// `env` sharing its buffers and config, with `keymaps` bound and `actions` registered.
    fn reassembled(
        env: &RuntimeEnv,
        keymaps: KeymapRegistry,
        actions: ActionRegistry,
    ) -> RuntimeEnv {
        RuntimeEnv::new(RuntimeParts {
            buffers: Arc::clone(env.buffers()),
            live_config: env.live_config().clone(),
            actions: Arc::new(actions),
            keymaps: Arc::new(keymaps),
            render: Arc::clone(env.render()),
            globals: env.globals().clone(),
            server_snapshot: env.server_snapshot().clone(),
            watcher: env.watcher().clone(),
            cwd: env.cwd().to_path_buf(),
        })
    }

    fn remove(widget_id: u64) -> WindowOp {
        WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(widget_id) }
    }

    #[test]
    fn writes_are_grouped_by_the_window_they_are_for() {
        let grouped = group_by_window(vec![(1, remove(10)), (2, remove(20)), (1, remove(11))]);

        assert_eq!(grouped.len(), 2, "two windows");
        assert_eq!(grouped[0].0, 1);
        assert_eq!(grouped[1].0, 2);
    }

    #[test]
    fn a_window_keeps_the_order_its_writes_were_queued_in() {
        let grouped = group_by_window(vec![(1, remove(10)), (2, remove(20)), (1, remove(11))]);

        let first = &grouped[0].1;
        assert_eq!(first.len(), 2);
        assert!(
            matches!(first[0], WindowOp::RemoveWidget { widget_id } if widget_id == WidgetId::from_raw(10))
        );
        assert!(
            matches!(first[1], WindowOp::RemoveWidget { widget_id } if widget_id == WidgetId::from_raw(11))
        );
    }

    #[test]
    fn an_action_for_a_window_that_has_closed_is_dropped_quietly() {
        let (mut runner, mut dispatched) = test_runner();
        let invocation =
            ActionInvocation::new(ActionId::new("test.absent"), ParamsSource::Unit, None);
        let bus = runner.bus();

        let outcome = runner.run_action_invocation(7, &invocation, &bus);

        assert!(outcome.is_ok(), "dropped, not failed: {outcome:?}");
        assert!(dispatched.try_recv().is_err(), "and nobody was told");
    }

    #[test]
    fn queued_writes_for_a_window_that_has_closed_are_dropped() {
        let (mut runner, _dispatched) = test_runner();

        let applied = runner.apply_queued_ops(vec![(
            7,
            WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(1) },
        )]);

        assert!(applied.is_ok(), "a window that is gone is not a failure: {applied:?}");
        assert!(runner.written_to.is_empty(), "and nothing is marked for repaint");
    }

    /// A window in the map, with an in-memory client nothing renders to.
    fn open_window(runner: &mut ServerRunner) -> WindowId {
        let handle = runner
            .env
            .buffers()
            .insert(BufferBuilder::new().scratch("scratch").build().expect("scratch buffer"));
        open_window_on(runner, handle)
    }

    /// A window in the map showing the buffer `handle` holds.
    fn open_window_on(runner: &mut ServerRunner, handle: BufferHandle) -> WindowId {
        let (transport, _server) = tarpc::transport::channel::unbounded();
        let client = KeydoClientClient::new(client::Config::default(), transport).spawn();
        let buffer = runner.env.buffers().get_from_handle(&handle);
        let window = Window::new_with_active_buffer(
            80,
            24,
            buffer,
            handle,
            runner.dispatch_sink.clone(),
            None,
            None,
            ClientEnv::default(),
            &runner.env,
        );
        let window_id = window.id();
        runner.windows.insert(window_id, WindowState { window, client, last_buffer: None });
        window_id
    }

    #[tokio::test]
    async fn an_action_arriving_mid_count_reads_what_is_pending() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let key = KeyEvent::from(crossterm::event::KeyCode::Char('3'));
        let window = &mut runner.windows.get_mut(&window_id).expect("open").window;

        let outcomes = window.on_key(
            KeyChord::from_crossterm(&key),
            CrosstermEvent::Key(key),
            &KeymapTrie::default(),
            ModeId::new("test.normal"),
            true,
        );

        assert!(outcomes.is_empty(), "a count alone fires nothing");
        assert_eq!(window.pending_keys().count, NonZeroUsize::new(3), "and stands until it does");
    }

    #[tokio::test]
    async fn keys_that_fired_a_keybind_are_in_effect_until_it_returns() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let keys = PendingKeysSnapshot::new(Vec::new(), NonZeroUsize::new(3));

        let mut observed = None;
        let outcome: Result<(), ()> = runner.with_keys_in_flight(window_id, keys, |runner| {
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

    const FLOATING_MODE: &str = "test.runner.floating";

    /// What has reached an [`FloatingProbe`].
    #[derive(Default)]
    struct ProbeHits {
        raw: AtomicUsize,
        poked: AtomicUsize,
        claimed: AtomicUsize,
        /// The count each poke and each claimed key came with, 0 for none.
        counts: Mutex<Vec<usize>>,
    }

    impl ProbeHits {
        fn note_count(&self, ctx: &CtxMut<'_, Of<FloatingProbe>>) {
            let count = ctx.pending_keys().count.map_or(0, NonZeroUsize::get);
            self.counts.lock().expect("not poisoned").push(count);
        }
    }

    struct FloatingProbe {
        hits: Arc<ProbeHits>,
    }

    impl Renderable for FloatingProbe {
        type Mount = Focus;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    impl Floatable for FloatingProbe {
        fn place(&self, _ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
            Some(Rect::new(0, 0, 4, 1))
        }
    }

    impl Focusable for FloatingProbe {
        fn handle_input(&mut self, _input: &TerminalInput, _ctx: &mut CtxMut<'_, Of<Self>>) {
            self.hits.raw.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FloatingMode;
    impl Mode for FloatingMode {
        const ID: &'static str = FLOATING_MODE;
        const TITLE: &'static str = "Floating";
        const DESCRIPTION: &'static str = "Mode for the floating probe.";
        type Widget = FloatingProbe;
    }

    register_mode!(FloatingMode);

    /// The mode a window's editor starts in, taking counts as Helix's does.
    struct EditorMode;
    impl Mode for EditorMode {
        const ID: &'static str = "core.editor.normal";
        const TITLE: &'static str = "Editor";
        const DESCRIPTION: &'static str = "The mode the editor starts in.";
        const COUNTS: bool = true;
        type Widget = Editor;
    }

    register_mode!(EditorMode);

    /// Counts a hit on the probe.
    struct Poke;

    impl Action for Poke {
        const ID: &'static str = "test.runner.poke";
        const TITLE: &'static str = "Poke";
        const DESCRIPTION: &'static str = "Counts a hit on the floating probe.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = WidgetTarget<FloatingProbe>;
    }

    impl WidgetActionIn<FloatingMode> for Poke {}

    /// Claims the next key for the probe.
    struct Grab;

    impl Action for Grab {
        const ID: &'static str = "test.runner.grab";
        const TITLE: &'static str = "Grab";
        const DESCRIPTION: &'static str = "Claims the next key for the floating probe.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = WidgetTarget<FloatingProbe>;
    }

    impl WidgetActionIn<FloatingMode> for Grab {}

    fn chord(c: char) -> KeyChord {
        KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() }
    }

    fn counting(counter: &Arc<AtomicUsize>) -> BindingInvocation {
        let counter = Arc::clone(counter);
        BindingInvocation::Inline(Arc::new(move |_ctx| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }))
    }

    fn press(runner: &mut ServerRunner, window_id: WindowId, c: char) {
        let key = KeyEvent::from(crossterm::event::KeyCode::Char(c));
        runner.handle_term(window_id, CrosstermEvent::Key(key)).expect("routed");
    }

    /// Counts the keys that reach it on the editor it is attached to, and how often it came off.
    struct Tally {
        hits: Arc<AtomicUsize>,
        detached: Arc<AtomicUsize>,
    }

    impl Attachment for Tally {
        const TITLE: &'static str = "Tally";
        type Widget = Editor;

        fn detached(self, _ctx: &mut CtxMut<'_, InWindow>) {
            self.detached.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Count;

    impl Action for Count {
        const ID: &'static str = "test.runner.count";
        const TITLE: &'static str = "Count";
        const DESCRIPTION: &'static str = "Counts a hit on the tally.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = AttachmentTarget<Tally>;
    }

    struct Finish;

    impl Action for Finish {
        const ID: &'static str = "test.runner.finish";
        const TITLE: &'static str = "Finish";
        const DESCRIPTION: &'static str = "Detaches the tally.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = AttachmentTarget<Tally>;
    }

    const ELSEWHERE_MODE: &str = "test.runner.elsewhere";

    /// Another mode for the editor to leave its own for.
    struct ElsewhereMode;
    impl Mode for ElsewhereMode {
        const ID: &'static str = ELSEWHERE_MODE;
        const TITLE: &'static str = "Elsewhere";
        const DESCRIPTION: &'static str = "A mode for the editor that is not its first.";
        type Widget = Editor;
    }

    register_mode!(ElsewhereMode);

    /// A window whose editor counts each of `editor_keys` into its counter, where a floating
    /// probe's `g` pokes it and its `c` claims the next key, and where a tally attached to the
    /// editor counts `g` and detaches on `d`.
    fn attachment_runner(editor_keys: &[(&str, &Arc<AtomicUsize>)]) -> (ServerRunner, WindowId) {
        let (runner, window_id, _dispatched) = attachment_runner_dispatching(editor_keys);
        (runner, window_id)
    }

    /// [`attachment_runner`], with the channel its dispatches land on.
    fn attachment_runner_dispatching(
        editor_keys: &[(&str, &Arc<AtomicUsize>)],
    ) -> (ServerRunner, WindowId, mpsc::UnboundedReceiver<ServerMsg>) {
        let (mut runner, dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();

        let mut keymaps = KeymapRegistry::default();
        let layer = keymaps.push_layer(LayerId::new("test"), 0);
        for (keys, counter) in editor_keys {
            layer.push_binding(Binding::new(
                KeyScope::Mode { widget_type: editor.widget_type(), mode: editor.mode() },
                KeySequence::new(keys.chars().map(chord).collect::<Vec<_>>()),
                counting(counter),
            ));
        }
        layer.bind::<FloatingMode>().action::<Poke>().keys("g");
        layer.bind::<FloatingMode>().action::<Grab>().keys("c");
        layer.bind::<Tally>().action::<Count>().keys("g");
        layer.bind::<Tally>().action::<Finish>().keys("d");

        let mut actions = ActionRegistryBuilder::new();
        actions
            .register_widget_action::<Poke>(None, |probe, _, ctx| {
                probe.hits.note_count(ctx);
                probe.hits.poked.fetch_add(1, Ordering::SeqCst);
                Ok(WidgetActionOutcome::done())
            })
            .expect("poke registers");
        actions
            .register_widget_action::<Grab>(None, |_, _, _| {
                Ok(WidgetActionOutcome::read_char(|probe: &mut FloatingProbe, key, ctx| {
                    probe.hits.note_count(ctx);
                    probe.hits.claimed.fetch_add(1, Ordering::SeqCst);
                    anyhow::ensure!(key != '!', "no such key");
                    Ok(WidgetActionOutcome::done())
                }))
            })
            .expect("grab registers");
        actions
            .register_attachment_action::<Count>(|tally, _editor, _, _| {
                tally.hits.fetch_add(1, Ordering::SeqCst);
                Ok(AttachmentFlow::Keep)
            })
            .expect("count registers");
        actions
            .register_attachment_action::<Finish>(|_, _, _, _| Ok(AttachmentFlow::Detach))
            .expect("finish registers");
        let actions = actions.finish().expect("action registry");
        runner.env = reassembled(&runner.env, keymaps, actions);

        (runner, window_id, dispatched)
    }

    /// Notes its name in the log, then does what the table lists for that name.
    struct Note;

    impl Action for Note {
        const ID: &'static str = "test.runner.note";
        const TITLE: &'static str = "Note";
        const DESCRIPTION: &'static str = "Notes a name and does what follows it.";
        const CATEGORY: &'static str = "test";
        type Params = String;
        type Target = WidgetTarget<Editor>;
    }

    fn note(name: &str) -> ActionInvocation {
        ActionInvocation::new(
            ActionId::of::<Note>(),
            ParamsSource::static_value(name.to_string()),
            Some(WidgetDispatch::Focused),
        )
    }

    /// Noted by name in the window it names, as a [`Note`] is.
    struct Heard;

    impl Event for Heard {
        type Scope = InWindow;
        type Payload = String;
    }

    /// What a note does once it is in the log.
    #[derive(Clone, Copy)]
    enum Then {
        /// Dispatches the action that notes this name.
        Act(&'static str),
        /// Dispatches the event that notes this name.
        Tell(&'static str),
        /// Types into the window's buffer; the edit is noted as `edited` when it is announced.
        Edit,
        /// Dispatches the event that notes this name once it is due, at once, and lets it fire.
        After(&'static str),
        /// [`Then::After`], keeping the timer where the test can cancel it.
        Arm(&'static str, &'static Armed),
    }

    /// The timers a note armed, for a test to cancel.
    type Armed = Mutex<Vec<Timer>>;

    type Log = Arc<Mutex<Vec<String>>>;

    /// The log, and what each name in it does next.
    struct Notes {
        log: Log,
        then: AHashMap<&'static str, Vec<Then>>,
        buffer: SharedBuffer,
    }

    impl Notes {
        fn note(&self, name: &str, ctx: &mut CtxMut<'_, InWindow>) {
            let window_id = ctx.window_id();
            self.log.lock().expect("log").push(name.to_string());
            for then in self.then.get(name).into_iter().flatten() {
                match *then {
                    Then::Act(name) => ctx.dispatch().dispatch_invocation_in(window_id, note(name)),
                    Then::Tell(name) => {
                        ctx.dispatch().dispatch_event_in::<Heard>(window_id, name.to_string());
                    }
                    Then::After(name) => {
                        let heard = name.to_string();
                        ctx.dispatch()
                            .dispatch_event_in_after::<Heard>(window_id, Duration::ZERO, heard)
                            .detach();
                    }
                    Then::Arm(name, armed) => {
                        let heard = name.to_string();
                        let timer = ctx.dispatch().dispatch_event_in_after::<Heard>(
                            window_id,
                            Duration::ZERO,
                            heard,
                        );
                        armed.lock().expect("armed").push(timer);
                    }
                    Then::Edit => {
                        let mut buffer = self.buffer.write();
                        let epoch = buffer.history().mutation_epoch();
                        let typed = [(0, 0, Some("x".into()))].into_iter();
                        let changes = Transaction::change(buffer.rope(), typed);
                        buffer
                            .apply(changes.changes(), epoch, &LanguageRegistry::default())
                            .expect("typed");
                    }
                }
            }
        }
    }

    /// A window whose editor notes each one-letter name in `then` when that key is pressed, every
    /// note doing what is listed for it, and the log the notes go to.
    fn noting_runner(
        then: &[(&'static str, &[Then])],
    ) -> (ServerRunner, WindowId, Log, mpsc::UnboundedReceiver<ServerMsg>) {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let buffer = runner.env.buffers().get_from_handle(&handle);
        let window_id = open_window_on(&mut runner, handle);
        let window = &runner.windows.get(&window_id).expect("open").window;
        let editor = window.focused_widget();

        let mut keymaps = KeymapRegistry::default();
        let layer = keymaps.push_layer(LayerId::new("test"), 0);
        for (key, _) in then.iter().filter(|(name, _)| name.len() == 1) {
            layer.push_binding(Binding::new(
                KeyScope::Mode { widget_type: editor.widget_type(), mode: editor.mode() },
                KeySequence::new(key.chars().map(chord).collect::<Vec<_>>()),
                BindingInvocation::Action(note(key)),
            ));
        }

        let log = Log::default();
        let notes = Arc::new(Notes {
            log: Arc::clone(&log),
            then: then.iter().map(|(name, then)| (*name, then.to_vec())).collect(),
            buffer,
        });

        let listening = Arc::clone(&notes);
        let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
            let (heard, edited) = (Arc::clone(&listening), Arc::clone(&listening));
            let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
            ctx.on::<Heard>().target(editor).call(
                move |_: &mut Editor,
                      told: &String,
                      ctx: &mut CtxMut<'_, Of<Editor>>|
                      -> anyhow::Result<()> {
                    heard.note(told, &mut ctx.in_window_mut());
                    Ok(())
                },
            );
            ctx.on::<BufferEdited>().target(editor).call(
                move |_: &mut Editor,
                      _: &BufferEdit,
                      _: &mut CtxMut<'_, Of<Editor>>|
                      -> anyhow::Result<()> {
                    edited.log.lock().expect("log").push("edited".to_string());
                    Ok(())
                },
            );
            Ok(())
        }));
        let bus = runner.bus();
        runner.run_keybind(window_id, listen, &bus).expect("the listeners register");
        // Off the loop here, so the selection the window's first settle announced went this way.
        while dispatched.try_recv().is_ok() {}

        let mut actions = ActionRegistryBuilder::new();
        actions
            .register_widget_action::<Note>(None, move |_, name, ctx| {
                notes.note(name, &mut ctx.in_window_mut());
                Ok(WidgetActionOutcome::done())
            })
            .expect("note registers");
        let actions = actions.finish().expect("action registry");
        runner.env = reassembled(&runner.env, keymaps, actions);

        (runner, window_id, log, dispatched)
    }

    fn keys(window_id: WindowId, keys: &str) -> VecDeque<ServerMsg> {
        keys.chars()
            .map(|c| {
                let key = KeyEvent::from(crossterm::event::KeyCode::Char(c));
                ServerMsg::ClientEvent {
                    window_id,
                    event: ClientEvent::Term(CrosstermEvent::Key(key)),
                }
            })
            .collect()
    }

    /// Handles `batch` as the run loop does, on the loop.
    async fn run_batch(runner: &mut ServerRunner, batch: VecDeque<ServerMsg>) {
        ON_LOOP.scope(runner.dispatch_sink.loop_id, runner.run_batch(batch)).await;
    }

    #[tokio::test]
    async fn what_a_key_dispatches_is_handled_before_the_keys_queued_behind_it() {
        let (mut runner, window_id, log, mut dispatched) =
            noting_runner(&[("a", &[Then::Act("after a")]), ("b", &[])]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        assert_eq!(*log.lock().expect("log"), ["a", "after a", "b"]);
        assert!(!runner.dispatch_sink.has_unhandled(), "nothing is left for later");
        assert!(dispatched.try_recv().is_err(), "and nothing went round the channel");
    }

    #[tokio::test]
    async fn an_action_and_all_it_leads_to_are_handled_before_the_action_sent_after_it() {
        let (mut runner, window_id, log, _dispatched) = noting_runner(&[
            ("a", &[Then::Act("x"), Then::Act("y")]),
            ("x", &[Then::Tell("heard")]),
            ("heard", &[Then::Act("after")]),
            ("b", &[]),
        ]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        assert_eq!(*log.lock().expect("log"), ["a", "x", "heard", "after", "y", "b"]);
    }

    #[tokio::test]
    async fn events_are_handled_in_the_order_sent_and_before_an_action_sent_ahead_of_them() {
        let (mut runner, window_id, log, _dispatched) = noting_runner(&[
            ("a", &[Then::Act("x"), Then::Tell("first"), Then::Tell("second")]),
            ("first", &[Then::Tell("third")]),
            ("b", &[]),
        ]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        assert_eq!(*log.lock().expect("log"), ["a", "first", "second", "third", "x", "b"]);
    }

    /// The next timer to come due, skipping whatever else reaches the channel first.
    async fn timer_due(dispatched: &mut mpsc::UnboundedReceiver<ServerMsg>) -> ServerMsg {
        loop {
            match dispatched.recv().await.expect("the runner holds the channel") {
                due @ ServerMsg::TimerDue { .. } => return due,
                _ => continue,
            }
        }
    }

    #[tokio::test]
    async fn a_timer_is_handled_once_it_comes_due_and_not_with_what_was_sent_beside_it() {
        let (mut runner, window_id, log, mut dispatched) =
            noting_runner(&[("a", &[Then::After("late"), Then::Tell("now")]), ("b", &[])]);

        run_batch(&mut runner, keys(window_id, "ab")).await;
        assert_eq!(*log.lock().expect("log"), ["a", "now", "b"]);

        let due = timer_due(&mut dispatched).await;
        run_batch(&mut runner, VecDeque::from([due])).await;
        assert_eq!(*log.lock().expect("log"), ["a", "now", "b", "late"]);
    }

    #[tokio::test]
    async fn a_timer_cancelled_after_it_came_due_is_not_handled() {
        static ARMED: Armed = Mutex::new(Vec::new());
        let (mut runner, window_id, log, mut dispatched) =
            noting_runner(&[("a", &[Then::Arm("late", &ARMED)])]);
        run_batch(&mut runner, keys(window_id, "a")).await;
        let due = timer_due(&mut dispatched).await;

        ARMED.lock().expect("armed").clear();
        run_batch(&mut runner, VecDeque::from([due])).await;

        assert_eq!(*log.lock().expect("log"), ["a"]);
    }

    #[tokio::test]
    async fn an_edit_is_announced_before_an_action_its_handler_dispatched() {
        let (mut runner, window_id, log, _dispatched) =
            noting_runner(&[("a", &[Then::Edit, Then::Act("x")])]);

        run_batch(&mut runner, keys(window_id, "a")).await;

        assert_eq!(*log.lock().expect("log"), ["a", "edited", "x"]);
    }

    #[tokio::test]
    async fn a_dispatch_from_a_task_the_loop_spawned_waits_behind_what_is_queued() {
        let (runner, window_id, _log, mut dispatched) = noting_runner(&[("a", &[])]);
        let bus = runner.bus();

        let spawned = async move {
            tokio::spawn(async move { bus.dispatch_invocation_in(window_id, note("a")) }).await
        };
        ON_LOOP.scope(runner.dispatch_sink.loop_id, spawned).await.expect("the task dispatches");

        assert!(!runner.dispatch_sink.has_unhandled());
        assert!(matches!(
            dispatched.try_recv(),
            Ok(ServerMsg::Dispatch { message: DispatchMessage::Action { .. } })
        ));
    }

    #[tokio::test]
    async fn a_dispatch_from_another_loop_waits_behind_what_is_queued() {
        let (runner, window_id, _log, mut dispatched) = noting_runner(&[("a", &[])]);
        let bus = runner.bus();

        ON_LOOP
            .scope(LoopId::next(), async { bus.dispatch_invocation_in(window_id, note("a")) })
            .await;

        assert!(!runner.dispatch_sink.has_unhandled());
        assert!(dispatched.try_recv().is_ok());
    }

    #[tokio::test]
    async fn many_dispatches_from_one_handler_are_all_handled_before_the_queued_input() {
        let burst = vec![Then::Act("w"); 2 * ServerRunner::MAX_DEPTH];
        let (mut runner, window_id, log, _dispatched) =
            noting_runner(&[("a", burst.as_slice()), ("b", &[])]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        let log = log.lock().expect("log");
        assert_eq!(log.iter().position(|name| name == "b"), Some(burst.len() + 1));
    }

    #[tokio::test]
    async fn actions_that_never_stop_give_way_to_the_queued_input() {
        let (mut runner, window_id, log, mut dispatched) = noting_runner(&[
            ("a", &[Then::Act("again")]),
            ("again", &[Then::Act("again")]),
            ("b", &[]),
        ]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        let log = log.lock().expect("log");
        let b = log.iter().position(|name| name == "b").expect("the next key still runs");
        assert_eq!(b, ServerRunner::MAX_DEPTH, "once the chain is that deep");
        assert!(log[b + 1..].iter().all(|name| name == "again"), "then the rest resume");
        assert!(runner.dispatch_sink.has_unhandled(), "and wait for the loop to come back");
        assert!(dispatched.try_recv().is_err(), "without going round the channel");
    }

    #[tokio::test]
    async fn events_that_never_stop_give_way_to_a_waiting_action_and_the_queued_input() {
        let (mut runner, window_id, log, _dispatched) = noting_runner(&[
            ("a", &[Then::Act("x"), Then::Tell("again")]),
            ("again", &[Then::Tell("again")]),
            ("b", &[]),
        ]);

        run_batch(&mut runner, keys(window_id, "ab")).await;

        let log = log.lock().expect("log");
        let deep = ServerRunner::MAX_DEPTH;
        assert_eq!(log[deep..deep + 2], ["x", "b"], "once the chain is that deep");
        assert!(log[deep + 2..].iter().all(|name| name == "again"), "then the rest resume");
        assert!(runner.dispatch_sink.has_unhandled(), "and wait for the loop to come back");
    }

    /// Mounts a probe over the editor the way an LSP reply would, between keys.
    fn mount_floating(
        runner: &mut ServerRunner,
        window_id: WindowId,
    ) -> (WidgetId, Arc<ProbeHits>) {
        let window = &runner.windows.get(&window_id).expect("open").window;
        let anchor = window.focused_widget().typed::<Editor>().expect("an editor");
        let hits = Arc::new(ProbeHits::default());
        let mounted = Arc::new(Mutex::new(None));
        let mount = {
            let (hits, mounted) = (Arc::clone(&hits), Arc::clone(&mounted));
            BindingInvocation::Inline(Arc::new(move |ctx| {
                let probe = FloatingProbe { hits: Arc::clone(&hits) };
                let handle = ctx.attach_floating_focus::<FloatingMode, _>(
                    anchor,
                    probe,
                    200,
                    Lifetime::WhileFocusedInMode,
                );
                *mounted.lock().unwrap() = Some(handle.handle().id());
                Ok(())
            }))
        };
        let bus = runner.bus();
        runner.run_keybind(window_id, mount, &bus).expect("the probe mounts");
        let widget_id = mounted.lock().unwrap().expect("mounted");
        (widget_id, hits)
    }

    #[tokio::test]
    async fn a_floating_attachment_takes_its_own_keys_and_leaves_the_rest_to_the_editor() {
        let (gg, k) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (mut runner, window_id) = attachment_runner(&[("gg", &gg), ("k", &k)]);
        let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();

        press(&mut runner, window_id, 'g');
        let (floating, hits) = mount_floating(&mut runner, window_id);
        let window = &runner.windows.get(&window_id).expect("open").window;
        assert_eq!(window.focused_widget(), editor, "focus stays put");

        press(&mut runner, window_id, 'g');
        assert_eq!(gg.load(Ordering::SeqCst), 1, "a sequence under way finishes as it began");
        assert_eq!(hits.poked.load(Ordering::SeqCst), 0);

        press(&mut runner, window_id, 'g');
        assert_eq!(hits.poked.load(Ordering::SeqCst), 1, "then g is the probe's");
        assert_eq!(gg.load(Ordering::SeqCst), 1);

        press(&mut runner, window_id, 'k');
        assert_eq!(k.load(Ordering::SeqCst), 1, "keys it does not bind are the editor's");

        press(&mut runner, window_id, 'z');
        assert_eq!(hits.raw.load(Ordering::SeqCst), 0, "and it never sees a raw key");

        runner
            .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
            .expect("the probe closes");
        press(&mut runner, window_id, 'g');
        press(&mut runner, window_id, 'g');
        assert_eq!(gg.load(Ordering::SeqCst), 2, "once it closes, g g is the editor's again");
    }

    #[tokio::test]
    async fn a_claim_ends_when_its_floating_attachment_does() {
        let x = Arc::new(AtomicUsize::new(0));
        let (mut runner, window_id) = attachment_runner(&[("x", &x)]);
        let (floating, hits) = mount_floating(&mut runner, window_id);
        press(&mut runner, window_id, 'c');

        runner
            .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
            .expect("the probe closes");
        press(&mut runner, window_id, 'x');

        assert_eq!(hits.claimed.load(Ordering::SeqCst), 0);
        assert_eq!(
            x.load(Ordering::SeqCst),
            1,
            "the key goes where it would have without the claim"
        );
    }

    #[tokio::test]
    async fn a_key_claimed_by_a_floating_attachment_reaches_it() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let (_, hits) = mount_floating(&mut runner, window_id);

        press(&mut runner, window_id, 'c');
        press(&mut runner, window_id, 'x');

        assert_eq!(hits.claimed.load(Ordering::SeqCst), 1);
        assert_eq!(hits.raw.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn an_action_no_key_fired_has_the_count_typed_so_far_and_not_a_waiting_ones() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let (_, hits) = mount_floating(&mut runner, window_id);
        let bus = runner.bus();
        let window = &runner.windows.get(&window_id).expect("open").window;
        let trie = window.keymap(runner.env.keymaps());
        let [poke, grab] = ['g', 'c'].map(|key| match trie.match_keys(&[chord(key)]) {
            KeymapMatch::Exact { invocation: BindingInvocation::Action(action) } => action.clone(),
            _ => panic!("the probe binds {key}"),
        });

        press(&mut runner, window_id, '3');
        press(&mut runner, window_id, 'c');
        runner.run_sent_action(window_id, &poke, &bus).expect("pokes");
        press(&mut runner, window_id, 'x');
        assert_eq!(
            *hits.counts.lock().expect("not poisoned"),
            [0, 3],
            "the 3 is the waiting one's"
        );

        press(&mut runner, window_id, '4');
        runner.run_sent_action(window_id, &grab, &bus).expect("waits");
        press(&mut runner, window_id, 'x');
        assert_eq!(*hits.counts.lock().expect("not poisoned"), [0, 3, 4]);
    }

    #[tokio::test]
    async fn an_action_that_fails_on_the_key_it_waited_for_tells_the_user_and_ends() {
        let (mut runner, window_id, mut dispatched) = attachment_runner_dispatching(&[]);
        mount_floating(&mut runner, window_id);
        press(&mut runner, window_id, 'c');

        let key = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Char('!')));
        runner.handle_term(window_id, key).expect_err("the action fails");

        let failed = Notification::error("Action failed: no such key (test.runner.grab)");
        assert_eq!(announced::<UserNotification>(&mut dispatched), [failed]);
        let window = &runner.windows.get(&window_id).expect("open").window;
        assert_eq!(window.claiming_action(), None);
    }

    /// What a tally attached to the editor has seen, and the handle to it.
    struct Attached {
        hits: Arc<AtomicUsize>,
        detached: Arc<AtomicUsize>,
        handle: AttachmentHandle<Tally>,
    }

    impl Attached {
        fn counts(&self) -> (usize, usize) {
            (self.hits.load(Ordering::SeqCst), self.detached.load(Ordering::SeqCst))
        }
    }

    /// Runs `run` with a context on `window_id` and settles, the way a plugin's reply is handled
    /// between keys.
    fn between_keys(
        runner: &mut ServerRunner,
        window_id: WindowId,
        run: impl Fn(&mut CtxMut<'_, InWindow>) + Send + Sync + 'static,
    ) {
        let inline = BindingInvocation::Inline(Arc::new(move |ctx| {
            run(ctx);
            Ok(())
        }));
        let bus = runner.bus();
        runner.run_keybind(window_id, inline, &bus).expect("runs");
        runner.settle_written();
    }

    fn attach_tally(
        runner: &mut ServerRunner,
        window_id: WindowId,
        lifetime: Lifetime,
    ) -> Attached {
        let window = &runner.windows.get(&window_id).expect("open").window;
        let editor = window.focused_widget().typed::<Editor>().expect("an editor");
        let (hits, detached) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let handle = Arc::new(Mutex::new(None));
        {
            let (hits, detached, handle) =
                (Arc::clone(&hits), Arc::clone(&detached), Arc::clone(&handle));
            between_keys(runner, window_id, move |ctx| {
                let tally = Tally { hits: Arc::clone(&hits), detached: Arc::clone(&detached) };
                *handle.lock().unwrap() = Some(ctx.attach(editor, tally, lifetime));
            });
        }
        let handle = handle.lock().unwrap().expect("attached");
        Attached { hits, detached, handle }
    }

    fn apply_modes(runner: &mut ServerRunner, window_id: WindowId, ops: Vec<WindowOp>) {
        let ops = ops.into_iter().map(|op| (window_id, op)).collect();
        runner.apply_queued_ops(ops).expect("the modes change");
        runner.settle_widgets(window_id);
    }

    #[tokio::test]
    async fn an_attachment_takes_its_own_keys_and_leaves_the_rest_to_its_widget() {
        let (gg, k) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (mut runner, window_id) = attachment_runner(&[("gg", &gg), ("k", &k)]);

        press(&mut runner, window_id, 'g');
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        press(&mut runner, window_id, 'g');
        assert_eq!(gg.load(Ordering::SeqCst), 1, "a sequence under way finishes as it began");
        assert_eq!(tally.counts(), (0, 0));

        press(&mut runner, window_id, 'g');
        assert_eq!(tally.counts(), (1, 0), "then g is the attachment's");
        press(&mut runner, window_id, 'k');
        assert_eq!(k.load(Ordering::SeqCst), 1, "keys it does not bind are the editor's");

        press(&mut runner, window_id, 'd');
        assert_eq!(tally.counts(), (1, 1), "detaching runs `detached` once");
        press(&mut runner, window_id, 'g');
        press(&mut runner, window_id, 'g');
        assert_eq!(gg.load(Ordering::SeqCst), 2, "once it detaches, g g is the editor's again");
        assert_eq!(tally.counts(), (1, 1));
    }

    #[tokio::test]
    async fn the_newest_attachment_lies_on_top_whether_it_floats_or_not() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let (floating, hits) = mount_floating(&mut runner, window_id);

        press(&mut runner, window_id, 'g');
        assert_eq!(hits.poked.load(Ordering::SeqCst), 1);
        assert_eq!(tally.counts(), (0, 0));

        let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        press(&mut runner, window_id, 'g');
        assert_eq!(newer.counts(), (1, 0), "attached after the probe, it lies over the probe");
        assert_eq!(hits.poked.load(Ordering::SeqCst), 1);

        runner
            .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
            .expect("the probe closes");
        press(&mut runner, window_id, 'd');
        press(&mut runner, window_id, 'g');
        assert_eq!(tally.counts(), (1, 0), "and under them both the first is still there");
    }

    #[tokio::test]
    async fn the_newest_attachment_takes_its_keys_until_it_detaches() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let older = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

        press(&mut runner, window_id, 'g');
        assert_eq!((older.counts(), newer.counts()), ((0, 0), (1, 0)));

        press(&mut runner, window_id, 'd');
        press(&mut runner, window_id, 'g');
        assert_eq!((older.counts(), newer.counts()), ((1, 0), (1, 1)));
    }

    #[tokio::test]
    async fn an_attachment_in_a_mode_waits_out_a_pushed_mode_and_comes_off_when_its_mode_is_left() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
        let elsewhere = ModeId::new(ELSEWHERE_MODE);

        apply_modes(&mut runner, window_id, vec![WindowOp::PushMode { focus_id, mode: elsewhere }]);
        press(&mut runner, window_id, 'g');
        assert_eq!(tally.counts(), (0, 0), "quiet under a pushed mode");

        apply_modes(&mut runner, window_id, vec![WindowOp::PopMode { focus_id }]);
        press(&mut runner, window_id, 'g');
        assert_eq!(tally.counts(), (1, 0), "live again once it is popped");

        apply_modes(&mut runner, window_id, vec![WindowOp::SetMode { focus_id, mode: elsewhere }]);
        assert_eq!(tally.counts(), (1, 1), "leaving its mode takes it off");
    }

    #[tokio::test]
    async fn an_attachment_until_detached_outlives_its_mode() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::UntilDetached);
        let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
        let elsewhere = ModeId::new(ELSEWHERE_MODE);

        apply_modes(&mut runner, window_id, vec![WindowOp::SetMode { focus_id, mode: elsewhere }]);
        press(&mut runner, window_id, 'g');

        assert_eq!(tally.counts(), (1, 0));
    }

    #[tokio::test]
    async fn a_handle_reaches_its_attachment_and_takes_it_off() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let handle = tally.handle;

        between_keys(&mut runner, window_id, move |ctx| {
            ctx.with_attachment(handle, |tally| {
                tally.hits.fetch_add(10, Ordering::SeqCst);
            });
        });
        assert_eq!(tally.counts(), (10, 0));

        between_keys(&mut runner, window_id, move |ctx| {
            ctx.detach(handle);
        });
        assert_eq!(tally.counts(), (10, 1));
        let window = &runner.windows.get(&window_id).expect("open").window;
        assert!(window.attachment::<Tally>(handle.id()).is_none());
    }

    #[tokio::test]
    async fn an_attachment_action_run_by_name_reaches_the_focused_widgets_newest() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let older = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

        let count = ActionInvocation::new(
            ActionId::of::<Count>(),
            ParamsSource::Unit,
            Some(WidgetDispatch::Focused),
        );
        let bus = runner.bus();
        runner.run_action_invocation(window_id, &count, &bus).expect("it runs");

        assert_eq!((older.counts(), newer.counts()), ((0, 0), (1, 0)));
    }

    #[tokio::test]
    async fn an_unregistered_action_a_plugin_sends_is_reported_once() {
        let (mut runner, window_id) = attachment_runner(&[]);

        for _ in 0..3 {
            let invocation =
                ActionInvocation::new(ActionId::new("test.unregistered"), ParamsSource::Unit, None);
            let message = DispatchMessage::Action { window_id, invocation };
            let msg = ServerMsg::Dispatch { message };
            runner.handle_message(msg, &mut VecDeque::new(), &mut HashSet::new()).await;
        }

        assert_eq!(runner.unknown_sent, HashSet::from([ActionId::new("test.unregistered")]));
    }

    #[tokio::test]
    async fn an_action_sent_by_type_is_aimed_where_its_registration_says() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

        let count = ActionInvocation::of::<Count>(());
        let bus = runner.bus();
        runner.run_action_invocation(window_id, &count, &bus).expect("it runs");

        assert_eq!(tally.counts(), (1, 0));
    }

    #[tokio::test]
    async fn an_attachment_action_run_by_name_passes_over_a_quieted_one() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
        let push = WindowOp::PushMode { focus_id, mode: ModeId::new(ELSEWHERE_MODE) };
        apply_modes(&mut runner, window_id, vec![push]);

        let count = ActionInvocation::new(
            ActionId::of::<Count>(),
            ParamsSource::Unit,
            Some(WidgetDispatch::Focused),
        );
        let bus = runner.bus();
        let ran = runner.run_action_invocation(window_id, &count, &bus);

        assert!(matches!(ran, Err(RunnerError::MissingAttachmentForAction { .. })), "{ran:?}");
        assert_eq!(tally.counts(), (0, 0));
    }

    #[tokio::test]
    async fn a_key_bound_to_an_attachment_already_off_does_nothing() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
        let handle = tally.handle;
        between_keys(&mut runner, window_id, move |ctx| {
            ctx.detach(handle);
        });

        let count = ActionInvocation::new(
            ActionId::of::<Count>(),
            ParamsSource::Unit,
            Some(WidgetDispatch::Attachment(handle.id())),
        );
        let bus = runner.bus();
        runner.run_action_invocation(window_id, &count, &bus).expect("no error to show");

        assert_eq!(tally.counts(), (0, 1));
    }

    /// Counts, as it settles, the tallies it sees on the editor beside it.
    struct Watcher {
        seen: Arc<AtomicUsize>,
    }

    impl Attachment for Watcher {
        const TITLE: &'static str = "Watcher";
        type Widget = Editor;

        fn settle(&mut self, _: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>) -> AttachmentFlow {
            self.seen.store(ctx.attached::<Tally>(ctx.handle()).count(), Ordering::SeqCst);
            AttachmentFlow::Keep
        }
    }

    #[tokio::test]
    async fn an_attachment_settling_sees_the_others_on_its_widget() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();
        let editor = editor.typed::<Editor>().expect("an editor");
        let seen = Arc::new(AtomicUsize::new(0));
        {
            let seen = Arc::clone(&seen);
            between_keys(&mut runner, window_id, move |ctx| {
                let watcher = Watcher { seen: Arc::clone(&seen) };
                let lifetime = Lifetime::WhileInMode;
                ctx.attach(editor, watcher, lifetime);
            });
        }

        attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

        assert_eq!(seen.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_attachment_action_with_nothing_attached_fails() {
        let (mut runner, window_id) = attachment_runner(&[]);

        let count = ActionInvocation::new(
            ActionId::of::<Count>(),
            ParamsSource::Unit,
            Some(WidgetDispatch::Focused),
        );
        let bus = runner.bus();
        let ran = runner.run_action_invocation(window_id, &count, &bus);

        assert!(matches!(ran, Err(RunnerError::MissingAttachmentForAction { .. })), "{ran:?}");
    }

    #[tokio::test]
    async fn closing_its_window_takes_an_attachment_off() {
        let (mut runner, window_id) = attachment_runner(&[]);
        let tally = attach_tally(&mut runner, window_id, Lifetime::UntilDetached);

        runner.close_window(window_id);

        assert_eq!(tally.counts(), (0, 1));
    }

    #[test]
    fn nothing_queued_groups_to_nothing() {
        assert!(group_by_window(Vec::new()).is_empty());
    }

    /// Counts its settles, and queues a removal of `target` on each one while `writes` lasts.
    struct Settler {
        settles: Arc<AtomicUsize>,
        target: WidgetId,
        writes: usize,
    }

    impl Renderable for Settler {
        type Mount = RenderOnly;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
        fn settle(&mut self, ctx: &mut CtxMut<'_, Of<Self>>) {
            self.settles.fetch_add(1, Ordering::SeqCst);
            if self.writes == 0 {
                return;
            }
            ctx.remove_widget(self.target);
            self.writes -= 1;
        }
    }

    /// Docks a [`Settler`] that removes `target` on its first `writes` settles.
    fn dock_settler(
        runner: &mut ServerRunner,
        window_id: WindowId,
        target: WidgetId,
        writes: usize,
    ) -> Arc<AtomicUsize> {
        let settles = Arc::new(AtomicUsize::new(0));
        let settler = Settler { settles: Arc::clone(&settles), target, writes };
        runner.windows.get_mut(&window_id).expect("open").window.add_docked_widget_with_id(
            WidgetId::from_raw(9090),
            DockedEntry::RenderOnly(RenderOnlyEntry::new(settler)),
            DockPosition::Bottom,
            1,
            50,
        );
        settles
    }

    fn memory_buffer(runner: &ServerRunner, text: &str) -> BufferHandle {
        runner.env.buffers().insert(
            BufferBuilder::new().from_rope("follow", Rope::from_str(text)).build().expect("buffer"),
        )
    }

    /// Changes `from..to` of the buffer to `text` as an edit no window made.
    fn buffer_edit(
        runner: &ServerRunner,
        handle: &BufferHandle,
        from: usize,
        to: usize,
        text: &str,
    ) {
        let buffer = runner.env.buffers().get_from_handle(handle);
        let mut buffer = buffer.write();
        let epoch = buffer.history().mutation_epoch();
        let text = (!text.is_empty()).then(|| text.into());
        let changes = Transaction::change(buffer.rope(), [(from, to, text)].into_iter());
        buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
    }

    /// Runs `read` with what a part in `window_id` reads.
    fn reading<R>(
        runner: &ServerRunner,
        window_id: WindowId,
        read: impl FnOnce(Ctx<'_, InWindow>) -> R,
    ) -> R {
        let bus = runner.bus();
        let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
        factory.read(&runner.windows.get(&window_id).expect("open").window, read)
    }

    fn cursor(runner: &ServerRunner, window_id: WindowId) -> usize {
        reading(runner, window_id, |ctx| {
            let editor = ctx.read_main::<Editor>().expect("an editor");
            let rope = editor.document().buffer().read().rope().clone();
            editor.document().selection().primary().cursor(rope.slice(..))
        })
    }

    /// Shows `handle`'s buffer in the window, with the cursor at `at` when given.
    fn show(
        runner: &mut ServerRunner,
        window_id: WindowId,
        handle: &BufferHandle,
        at: Option<usize>,
    ) {
        let bus = runner.bus();
        let ops = {
            let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
            let window = &runner.windows.get(&window_id).expect("open").window;
            let show = |ctx: &mut CtxMut<'_, InWindow>| match at {
                Some(at) => {
                    let at = keydo_core::selection::Selection::point(at);
                    ctx.set_active_buffer_with_selection(handle.clone(), at)
                }
                None => ctx.set_active_buffer(handle.clone()),
            };
            factory.in_window(window, show).1
        };
        runner.apply_queued_ops(ops).expect("applies");
        runner.settle_widgets(window_id);
    }

    #[tokio::test]
    async fn a_buffer_opens_where_a_closed_window_left_it() {
        let (mut runner, _dispatched) = test_runner();
        let shared = memory_buffer(&runner, "one two three");
        let (here, there) = (open_window(&mut runner), open_window(&mut runner));
        show(&mut runner, there, &shared, Some(8));

        runner.close_window(there);
        show(&mut runner, here, &shared, None);

        assert_eq!(cursor(&runner, here), 8);
    }

    #[tokio::test]
    async fn a_window_still_showing_a_buffer_does_not_move_where_another_left_it() {
        let (mut runner, _dispatched) = test_runner();
        let shared = memory_buffer(&runner, "one two three");
        let other = memory_buffer(&runner, "other");
        let (here, there) = (open_window(&mut runner), open_window(&mut runner));
        show(&mut runner, here, &shared, Some(8));
        show(&mut runner, here, &other, None);

        show(&mut runner, there, &shared, Some(4));
        buffer_edit(&runner, &shared, 0, 4, "");
        runner.announce_edits();
        show(&mut runner, here, &shared, None);

        assert_eq!(cursor(&runner, here), 4, "at `three`, which an edit moved");
    }

    fn announced_versions(dispatched: &mut mpsc::UnboundedReceiver<ServerMsg>) -> Vec<u64> {
        std::iter::from_fn(|| dispatched.try_recv().ok())
            .filter_map(|msg| match msg {
                ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                    event.payload::<BufferEdited>().map(|edit| edit.version)
                }
                _ => None,
            })
            .collect()
    }

    fn announced<E: Event>(dispatched: &mut mpsc::UnboundedReceiver<ServerMsg>) -> Vec<E::Payload>
    where
        E::Payload: Clone,
    {
        std::iter::from_fn(|| dispatched.try_recv().ok())
            .filter_map(|msg| match msg {
                ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                    event.payload::<E>().cloned()
                }
                _ => None,
            })
            .collect()
    }

    struct SetScrolloff;

    impl Action for SetScrolloff {
        const ID: &'static str = "test.runner.set_scrolloff";
        const TITLE: &'static str = "Set Scrolloff";
        const DESCRIPTION: &'static str = "Sets the scrolloff.";
        const CATEGORY: &'static str = "test";
        type Params = u16;
        type Target = ();
    }

    impl SettingAction for SetScrolloff {
        fn apply(rows: &u16, config: &mut GlobalConfig) -> bool {
            let changed = config.editor.scrolloff != *rows;
            config.editor.scrolloff = *rows;
            changed
        }
    }

    struct ToggleSoftWrap;

    impl Action for ToggleSoftWrap {
        const ID: &'static str = "test.runner.toggle_soft_wrap";
        const TITLE: &'static str = "Toggle Soft Wrap";
        const DESCRIPTION: &'static str = "Flips soft wrap.";
        const CATEGORY: &'static str = "test";
        type Params = ();
        type Target = ();
    }

    impl SettingAction for ToggleSoftWrap {
        fn apply(_: &(), config: &mut GlobalConfig) -> bool {
            config.editor.soft_wrap.enable = !config.editor.soft_wrap.enable;
            true
        }
    }

    struct SetTheme;

    impl Action for SetTheme {
        const ID: &'static str = "test.runner.set_theme";
        const TITLE: &'static str = "Set Theme";
        const DESCRIPTION: &'static str = "Sets the theme.";
        const CATEGORY: &'static str = "test";
        type Params = String;
        type Target = ();
    }

    impl SettingAction for SetTheme {
        fn apply(name: &String, config: &mut GlobalConfig) -> bool {
            config.theme.name = name.clone();
            true
        }
    }

    /// A runner on a runtime of its own, so switching its theme leaves other tests' alone.
    fn runner_with_own_runtime() -> (ServerRunner, mpsc::UnboundedReceiver<ServerMsg>) {
        let runtime = Arc::new(GlobalRuntime::built_in().expect("runtime"));
        let env = test_env();
        let config = Arc::clone(&env.live_config().load().config);
        let (live_config, writer) = LiveConfig::new(config, runtime);
        runner_on(env.with_live_config(live_config), writer)
    }

    #[tokio::test]
    async fn a_changed_setting_is_what_handlers_read_next() {
        let (mut runner, _dispatched) = test_runner();

        let changed = runner.configure(&SettingChange::new::<ToggleSoftWrap>(()));

        assert!(changed.expect("configures"));
        assert!(runner.env.live_config().load().config.editor.soft_wrap.enable);
    }

    #[tokio::test]
    async fn a_setting_set_to_what_it_is_changes_nothing() {
        let (mut runner, _dispatched) = test_runner();
        let before = runner.env.live_config().load();
        let scrolloff = before.config.editor.scrolloff;

        let changed = runner.configure(&SettingChange::new::<SetScrolloff>(scrolloff));

        assert!(!changed.expect("configures"));
        assert!(Arc::ptr_eq(&runner.env.live_config().load(), &before));
    }

    #[tokio::test]
    async fn a_changed_setting_settles_every_window() {
        let (mut runner, _dispatched) = test_runner();
        let first = open_window(&mut runner);
        let second = open_window(&mut runner);
        let first_settles = dock_settler(&mut runner, first, WidgetId::from_raw(4242), 0);
        let second_settles = dock_settler(&mut runner, second, WidgetId::from_raw(4242), 0);

        runner.configure(&SettingChange::new::<ToggleSoftWrap>(())).expect("configures");

        assert_eq!(first_settles.load(Ordering::SeqCst), 1);
        assert_eq!(second_settles.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_new_theme_replaces_the_runtime_on_the_same_languages() {
        let (mut runner, _dispatched) = runner_with_own_runtime();
        let before = runner.env.live_config().load();

        let theme = SettingChange::new::<SetTheme>(NOCTIS_BORDO.to_string());
        runner.configure(&theme).expect("configures");

        let after = runner.env.live_config().load();
        assert_eq!(after.runtime.theme().name(), NOCTIS_BORDO);
        assert_eq!(after.config.theme.name, NOCTIS_BORDO);
        assert_eq!(after.revision, before.revision + 1);
        assert!(std::ptr::eq(after.runtime.languages(), before.runtime.languages()));
    }

    #[tokio::test]
    async fn a_theme_that_does_not_load_leaves_the_config_and_runtime_as_they_were() {
        let (mut runner, _dispatched) = runner_with_own_runtime();
        let before = runner.env.live_config().load();

        let changed = runner.configure(&SettingChange::new::<SetTheme>("no_such_theme"));

        assert!(matches!(changed, Err(RunnerError::Reconfigure { .. })));
        assert!(Arc::ptr_eq(&runner.env.live_config().load(), &before));
    }

    #[tokio::test]
    async fn a_removed_buffer_is_announced_closed_once() {
        let (mut runner, mut dispatched) = test_runner();
        let id = memory_buffer(&runner, "hello").id();

        runner.env.buffers().remove(id).expect("no handle is held");
        runner.flush_buffer_events();
        runner.flush_buffer_events();

        assert_eq!(announced::<BufferClosed>(&mut dispatched), [id]);
    }

    #[tokio::test]
    async fn a_retargeted_buffer_is_announced_once() {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "");
        let file = keydo_core::buffer::core::Buffer::from_rope_with_source(
            BufferSource::File { path: PathBuf::from("/work/a.rs"), load: FileLoad::Complete },
            Rope::new(),
            None,
        );
        let moved = runner.env.buffers().insert(file);

        runner.env.buffers().retarget(&[
            (handle.id(), PathBuf::from("/work/scratch.rs")),
            (moved.id(), PathBuf::from("/work/b.rs")),
        ]);
        runner.flush_buffer_events();
        runner.flush_buffer_events();

        let retarget =
            Retarget::new(moved.id(), PathBuf::from("/work/a.rs"), PathBuf::from("/work/b.rs"));
        assert_eq!(announced::<BufferRetargeted>(&mut dispatched), [retarget]);
    }

    fn file_buffer(runner: &ServerRunner, path: &Path) -> BufferHandle {
        let buffer = BufferBuilder::new().from_file(path.to_path_buf()).build().expect("buffer");
        runner.env.buffers().insert(buffer)
    }

    #[tokio::test]
    async fn the_directory_of_each_open_file_is_watched_until_it_closes() {
        let (mut runner, _dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("watched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);

        runner.flush_buffer_events();
        let watched = canonical(dir.path());
        assert!(runner.buffer_watcher.watches(&watched));

        let id = handle.id();
        drop(handle);
        runner.env.buffers().remove(id).expect("removed");
        runner.flush_buffer_events();
        assert!(!runner.buffer_watcher.watches(&watched));
    }

    /// The next thing the file watcher found, as the main loop would receive it, unwarned.
    async fn next_disk_change(
        dispatched: &mut mpsc::UnboundedReceiver<ServerMsg>,
    ) -> (BufferId, DiskCheck) {
        let found = async {
            loop {
                match dispatched.recv().await.expect("the runner's channel is open") {
                    ServerMsg::Disk { buffer_id, check } => return (buffer_id, check),
                    ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                        assert!(
                            !event.is::<UserNotification>(),
                            "warned before the watcher found it"
                        );
                    }
                    _ => continue,
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), found).await.expect("the watcher saw it")
    }

    #[tokio::test]
    async fn a_file_changed_on_disk_is_reloaded_into_its_buffer() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("watched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);
        runner.flush_buffer_events();

        fs::write(&path, "three\n").expect("change it on disk");
        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        runner.settle_disk(buffer_id, check);

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "three\n");
        assert!(!buffer.read().is_modified());
        assert_eq!(announced::<BufferRefreshed>(&mut dispatched), [handle.id()]);
    }

    #[tokio::test]
    async fn a_conflict_is_warned_about_once() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("watched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);
        runner.flush_buffer_events();
        buffer_edit(&runner, &handle, 0, 0, "x");
        let stamp = FileStamp { modified: SystemTime::UNIX_EPOCH, len: 9 };

        runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));
        runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));

        assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);
    }

    /// `change` as the watcher would find it in `handle`'s buffer now.
    fn found(runner: &ServerRunner, handle: &BufferHandle, change: DiskChange) -> DiskCheck {
        let basis =
            Basis::of(&runner.env.buffers().get_from_handle(handle).read()).expect("a file");
        DiskCheck::new(basis, change)
    }

    #[tokio::test]
    async fn a_reload_that_lost_to_typing_warns_instead() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("watched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);
        runner.flush_buffer_events();
        fs::write(&path, "twenty\n").expect("change it on disk");
        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        buffer_edit(&runner, &handle, 0, 0, "x");

        runner.settle_disk(buffer_id, check);

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "xone\n");
        assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);
    }

    #[tokio::test]
    async fn coming_back_to_the_editor_looks_at_every_open_file_again() {
        let (mut runner, mut dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("unwatched.txt");
        fs::write(&path, "one\n").expect("write");
        // Never followed, so no watcher sees the change.
        let handle = file_buffer(&runner, &path);
        fs::write(&path, "three\n").expect("change it on disk");

        runner.handle_term(window_id, CrosstermEvent::FocusGained).expect("routed");

        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        assert_eq!(buffer_id, handle.id());
        assert!(matches!(check.change, DiskChange::Changed(_)));
    }

    #[tokio::test]
    async fn a_window_is_inactive_while_its_terminal_lacks_focus() {
        let (mut runner, _dispatched) = test_runner();
        let [here, there] = [open_window(&mut runner), open_window(&mut runner)];
        let active = |runner: &ServerRunner| {
            [here, there].map(|id| runner.windows.get(&id).expect("open").window.is_active())
        };
        assert_eq!(active(&runner), [true, true], "until a terminal says otherwise");

        runner.handle_term(here, CrosstermEvent::FocusLost).expect("routed");
        assert_eq!(active(&runner), [false, true]);

        runner.handle_term(here, CrosstermEvent::FocusGained).expect("routed");
        assert_eq!(active(&runner), [true, true]);
    }

    /// What a look at `handle`'s file finds now, taken off the runtime as the watcher takes it.
    fn looked(runner: &ServerRunner, handle: &BufferHandle) -> DiskCheck {
        let buffer = runner.env.buffers().get_from_handle(handle);
        thread::scope(|scope| scope.spawn(|| check_disk(&buffer)).join())
            .expect("looked")
            .expect("readable")
            .expect("changed")
    }

    /// An unwatched file changed twice on disk, each change looked at before either settles.
    fn changed_twice(runner: &ServerRunner, dir: &Path) -> (BufferHandle, [DiskCheck; 2]) {
        let path = dir.join("unwatched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(runner, &path);
        fs::write(&path, "twenty\n").expect("change it on disk");
        let first = looked(runner, &handle);
        fs::write(&path, "three hundred\n").expect("change it again");
        let second = looked(runner, &handle);
        (handle, [first, second])
    }

    #[tokio::test]
    async fn changes_settled_in_order_end_on_the_newest_text() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let (handle, checks) = changed_twice(&runner, dir.path());

        for check in checks {
            runner.settle_disk(handle.id(), check);
        }
        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        runner.settle_disk(buffer_id, check);

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "three hundred\n");
    }

    #[tokio::test]
    async fn changes_settled_out_of_order_end_on_the_newest_text() {
        let (mut runner, _dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let (handle, checks) = changed_twice(&runner, dir.path());

        for check in checks.into_iter().rev() {
            runner.settle_disk(handle.id(), check);
        }

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "three hundred\n");
    }

    #[tokio::test]
    async fn a_change_seen_twice_is_not_a_conflict_with_typing_after_it() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("unwatched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);
        fs::write(&path, "twenty\n").expect("change it on disk");
        let (first, again) = (looked(&runner, &handle), looked(&runner, &handle));

        runner.settle_disk(handle.id(), first);
        buffer_edit(&runner, &handle, 0, 0, "x");
        runner.settle_disk(handle.id(), again);

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "xtwenty\n");
        assert!(announced::<UserNotification>(&mut dispatched).is_empty());
    }

    #[tokio::test]
    async fn a_conflict_with_no_unsaved_changes_left_reloads_instead() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("unwatched.txt");
        fs::write(&path, "one\n").expect("write");
        let handle = file_buffer(&runner, &path);
        fs::write(&path, "twenty\n").expect("change it on disk");
        let stamp = FileStamp::of(&fs::metadata(&path).expect("stat")).expect("stamped");

        runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Conflicted { stamp }));
        let (buffer_id, check) = next_disk_change(&mut dispatched).await;
        runner.settle_disk(buffer_id, check);

        let buffer = runner.env.buffers().get_from_handle(&handle);
        assert_eq!(buffer.read().rope(), "twenty\n");
        assert!(announced::<UserNotification>(&mut dispatched).is_empty());
    }

    #[tokio::test]
    async fn a_deletion_seen_where_a_buffer_used_to_be_is_not_reported() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        fs::write(&from, "one\n").expect("write");
        let handle = file_buffer(&runner, &from);
        let missing = found(&runner, &handle, DiskChange::Missing);
        fs::rename(&from, &to).expect("rename");
        runner.env.buffers().retarget(&[(handle.id(), to)]);

        runner.settle_disk(handle.id(), missing);

        assert!(runner.env.buffers().get_from_handle(&handle).read().exists());
        assert!(announced::<UserNotification>(&mut dispatched).is_empty());
    }

    #[tokio::test]
    async fn a_deletion_warning_for_the_old_path_does_not_hide_one_for_the_new_path() {
        let (mut runner, mut dispatched) = test_runner();
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        fs::write(&from, "one").unwrap();
        let handle = file_buffer(&runner, &from);
        runner.flush_buffer_events();
        fs::remove_file(&from).unwrap();
        runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Missing));
        assert_eq!(announced::<UserNotification>(&mut dispatched).len(), 1);

        fs::write(&to, "one").unwrap();
        runner.env.buffers().retarget(&[(handle.id(), to.clone())]);
        runner.env.buffers().get_from_handle(&handle).write().set_exists(true);
        runner.flush_buffer_events();
        fs::remove_file(&to).unwrap();
        runner.settle_disk(handle.id(), found(&runner, &handle, DiskChange::Missing));
        let warnings = announced::<UserNotification>(&mut dispatched);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("b.txt"));
    }

    #[tokio::test]
    async fn a_moved_file_is_watched_in_its_new_directory() {
        let (mut runner, _dispatched) = test_runner();
        let root = tempfile::tempdir().expect("tempdir");
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        fs::create_dir(&from).expect("from");
        fs::create_dir(&to).expect("to");
        let handle = file_buffer(&runner, &from.join("a.txt"));
        runner.flush_buffer_events();
        assert!(runner.buffer_watcher.watches(&canonical(&from)));

        runner.env.buffers().retarget(&[(handle.id(), to.join("a.txt"))]);
        runner.flush_buffer_events();

        assert!(runner.buffer_watcher.watches(&canonical(&to)));
        assert!(!runner.buffer_watcher.watches(&canonical(&from)));
    }

    #[tokio::test]
    async fn a_file_in_a_directory_deleted_and_put_back_is_still_followed() {
        let (mut runner, mut dispatched) = test_runner();
        let root = tempfile::tempdir().expect("tempdir");
        let sub = root.path().join("sub");
        fs::create_dir(&sub).expect("sub");
        fs::write(sub.join("a.txt"), "one\n").expect("write");
        let handle = file_buffer(&runner, &sub.join("a.txt"));
        runner.flush_buffer_events();

        fs::remove_dir_all(&sub).expect("delete");
        fs::create_dir(&sub).expect("back");
        fs::write(sub.join("a.txt"), "twenty\n").expect("write again");

        let buffer_id = loop {
            let (buffer_id, check) = next_disk_change(&mut dispatched).await;
            if matches!(check.change, DiskChange::Changed(_)) {
                break buffer_id;
            }
        };
        assert_eq!(buffer_id, handle.id());
    }

    #[tokio::test]
    async fn a_buffer_becoming_modified_is_announced_once() {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");

        buffer_edit(&runner, &handle, 0, 0, "a");
        runner.flush_buffer_events();
        buffer_edit(&runner, &handle, 0, 0, "b");
        runner.flush_buffer_events();

        assert_eq!(
            announced::<BufferModifiedChanged>(&mut dispatched),
            [ModifiedChange::new(handle.id(), true)]
        );
    }

    #[tokio::test]
    async fn an_edit_is_followed_before_a_window_settles() {
        let (mut runner, _dispatched) = test_runner();
        let handle = memory_buffer(&runner, "d");
        let a = open_window_on(&mut runner, handle.clone());
        let b = open_window_on(&mut runner, handle.clone());
        buffer_edit(&runner, &handle, 0, 0, "hello worl");
        runner.flush_buffer_events();
        assert_eq!((cursor(&runner, a), cursor(&runner, b)), (10, 10));

        buffer_edit(&runner, &handle, 0, 6, "");
        runner.settle_widgets(b);
        runner.flush_buffer_events();

        assert_eq!(cursor(&runner, b), 4, "on the `d`, not clamped to the end and then moved");
    }

    #[tokio::test]
    async fn every_window_showing_an_edited_buffer_is_marked_and_each_edit_announced_once() {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let a = open_window_on(&mut runner, handle.clone());
        let b = open_window_on(&mut runner, handle.clone());
        let elsewhere = open_window(&mut runner);

        buffer_edit(&runner, &handle, 0, 0, "a");
        runner.settle_widgets(elsewhere);
        buffer_edit(&runner, &handle, 0, 0, "b");
        runner.flush_buffer_events();

        assert!(runner.written_to.contains(&a) && runner.written_to.contains(&b));
        assert!(!runner.written_to.contains(&elsewhere), "it shows another buffer");
        assert_eq!(
            announced_versions(&mut dispatched),
            [1, 2],
            "the edit followed at the settle is announced with the next, in order"
        );
    }

    #[tokio::test]
    async fn a_window_is_settled_again_after_what_its_settles_queued() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let doomed = WidgetId::from_raw(9091);
        runner.windows.get_mut(&window_id).expect("open").window.add_docked_widget_with_id(
            doomed,
            DockedEntry::RenderOnly(RenderOnlyEntry::new(Poked)),
            DockPosition::Bottom,
            1,
            51,
        );
        let settles = dock_settler(&mut runner, window_id, doomed, 1);

        runner.settle_widgets(window_id);

        let poked = reading(&runner, window_id, |ctx| ctx.read_all::<Poked>().count());
        assert_eq!(poked, 0, "the op applied");
        assert_eq!(settles.load(Ordering::SeqCst), 2, "and the window settled once more after it");
    }

    #[tokio::test]
    async fn a_settle_that_never_stops_writing_is_given_up_on() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), usize::MAX);

        runner.settle_widgets(window_id);

        assert_eq!(settles.load(Ordering::SeqCst), SETTLE_PASSES);
    }

    /// Types `x` into its buffer on its first settle.
    struct Typist {
        buffer: SharedBuffer,
        typed: bool,
    }

    impl Renderable for Typist {
        type Mount = RenderOnly;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
        fn settle(&mut self, _ctx: &mut CtxMut<'_, Of<Self>>) {
            if std::mem::replace(&mut self.typed, true) {
                return;
            }
            let mut buffer = self.buffer.write();
            let epoch = buffer.history().mutation_epoch();
            let changes =
                Transaction::change(buffer.rope(), [(0, 0, Some("x".into()))].into_iter());
            buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
        }
    }

    #[tokio::test]
    async fn an_edit_made_by_a_settle_is_announced_before_the_runner_waits() {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let typing = open_window_on(&mut runner, handle.clone());
        let following = open_window_on(&mut runner, handle.clone());
        let typist = Typist { buffer: runner.env.buffers().get_from_handle(&handle), typed: false };
        runner.windows.get_mut(&typing).expect("open").window.add_docked_widget_with_id(
            WidgetId::from_raw(9191),
            DockedEntry::RenderOnly(RenderOnlyEntry::new(typist)),
            DockPosition::Bottom,
            1,
            50,
        );
        runner.written_to.insert(typing);

        let repaint = runner.settle_written();

        let edits = announced::<BufferEdited>(&mut dispatched);
        assert_eq!(edits.iter().map(|edit| edit.buffer_id).collect::<Vec<_>>(), [handle.id()]);
        assert!(repaint.contains(&following), "the window following the edit is settled too");
        assert_eq!(cursor(&runner, following), 1);
    }

    /// Addressed to the window it names, and about nothing.
    struct Knock;

    impl Event for Knock {
        type Scope = InWindow;
        type Payload = ();
    }

    #[tokio::test]
    async fn a_new_window_settles_for_its_first_frame_without_open_handlers() {
        let (mut runner, _dispatched) = test_runner();
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("client");
        let _listener = UnixListener::bind(&socket).expect("callback socket");
        let window_id =
            runner.handle_init(80, 24, socket, ClientEnv::default(), None).await.expect("open");

        assert!(runner.settled.contains(&window_id));
        assert_eq!(runner.settle_written(), HashSet::from([window_id]));
    }

    #[tokio::test]
    async fn a_window_opens_panes_with_the_environment_its_client_sent() {
        let multiplexer = Arc::new(RecordingMultiplexer::default());
        let env = runtime::env_with_multiplexer(EditorConfig::default(), multiplexer.clone());
        let (_, writer) = runtime::env_and_writer(EditorConfig::default());
        let (mut runner, _dispatched) = runner_on(env, writer);
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("client");
        let _listener = UnixListener::bind(&socket).expect("callback socket");
        let client_env = ClientEnv::from_iter([("REX_BLOCK", "block:1")]);
        let splash: crate::SplashFactory =
            Arc::new(|| FocusEntry::new::<FloatingMode>(FloatingProbe { hits: Arc::default() }));

        for splash_factory in [None, Some(splash)] {
            runner.splash_factory = splash_factory;
            let window_id = runner
                .handle_init(80, 24, socket.clone(), client_env.clone(), None)
                .await
                .expect("open");
            let bus = runner.bus();
            let window = &runner.windows.get(&window_id).expect("open").window;
            CtxFactory::new(&runner.env, &bus, &runner.windows)
                .read(window, |ctx| Command::new("yazi").run_in_pane(ctx, LaunchMode::Float))
                .expect("pane opens");
        }

        let sent: Vec<_> = multiplexer.panes().into_iter().map(|pane| pane.client_env).collect();
        assert_eq!(sent, [client_env.clone(), client_env]);
    }

    #[tokio::test]
    async fn an_addressed_event_nothing_takes_leaves_its_window_alone() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);

        let repaint =
            runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

        assert!(!repaint, "nothing to repaint");
        assert_eq!(settles.load(Ordering::SeqCst), 0, "and nothing settled");
    }

    #[tokio::test]
    async fn a_redraw_repaints_a_window_and_settles_nothing() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
        let (mut batch, mut repaint) = (VecDeque::new(), HashSet::new());

        let redraw = ServerMsg::Dispatch { message: DispatchMessage::Redraw };
        runner.handle_at(0, redraw, &mut batch, &mut repaint).await;

        assert!(repaint.contains(&window_id));
        assert_eq!(settles.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_window_settled_after_it_was_written_into_is_repainted_and_not_settled_again() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
        let written =
            vec![(window_id, WindowOp::RemoveWidget { widget_id: WidgetId::from_raw(1) })];
        runner.apply_queued_ops(written).expect("applied");

        runner.settle_widgets(window_id);
        let repaint = runner.settle_written();

        assert_eq!(settles.load(Ordering::SeqCst), 1);
        assert!(repaint.contains(&window_id));
    }

    #[tokio::test]
    async fn an_inline_key_binding_settles_its_window() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
        let (bus, ran) = (runner.bus(), Arc::new(AtomicUsize::new(0)));

        runner.run_keybind(window_id, counting(&ran), &bus).expect("the binding runs");

        assert_eq!(settles.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_addressed_event_a_widget_takes_settles_and_repaints_its_window() {
        let (mut runner, _dispatched) = test_runner();
        let window_id = open_window(&mut runner);
        let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
            let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
            ctx.on::<Knock>().target(editor).call(
                |_: &mut Editor, _: &(), _: &mut CtxMut<'_, Of<Editor>>| -> anyhow::Result<()> {
                    Ok(())
                },
            );
            Ok(())
        }));
        let bus = runner.bus();
        runner.run_keybind(window_id, listen, &bus).expect("the listener registers");
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);

        let repaint =
            runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

        assert!(repaint, "repainted");
        assert_eq!(settles.load(Ordering::SeqCst), 1, "after settling");
    }

    #[tokio::test]
    async fn a_widget_takes_an_event_once_its_editor_has_followed_the_text() {
        let (mut runner, _dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let window_id = open_window_on(&mut runner, handle.clone());
        let seen = Arc::new(AtomicUsize::new(usize::MAX));
        let saw = Arc::clone(&seen);
        let listen = BindingInvocation::Inline(Arc::new(move |ctx| {
            let saw = Arc::clone(&saw);
            let editor = ctx.main_widget().typed::<Editor>().expect("an editor").handle();
            ctx.on::<Knock>().target(editor).call(
                move |editor: &mut Editor,
                      _: &(),
                      _: &mut CtxMut<'_, Of<Editor>>|
                      -> anyhow::Result<()> {
                    let text = editor.document().buffer().read().rope().clone();
                    let cursor = editor.document().selection().primary().cursor(text.slice(..));
                    saw.store(cursor, Ordering::SeqCst);
                    Ok(())
                },
            );
            Ok(())
        }));
        let bus = runner.bus();
        runner.run_keybind(window_id, listen, &bus).expect("the listener registers");
        let before = cursor(&runner, window_id);
        // An edit no window made, as a plugin's handler for the same event makes one.
        buffer_edit(&runner, &handle, 0, 0, "ab");

        runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

        let after = cursor(&runner, window_id);
        assert_ne!(after, before, "the edit moved the cursor");
        assert_eq!(seen.load(Ordering::SeqCst), after, "and the widget saw it moved");
    }

    #[tokio::test]
    async fn an_addressed_event_settles_and_repaints_a_window_already_written_into() {
        let (mut runner, _dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let window_id = open_window_on(&mut runner, handle.clone());
        let settles = dock_settler(&mut runner, window_id, WidgetId::from_raw(4242), 0);
        buffer_edit(&runner, &handle, 0, 0, "x");
        runner.follow_edits();

        let repaint =
            runner.deliver_addressed(window_id, &AnyEvent::new_in::<Knock>(window_id, ()));

        assert!(repaint, "repainted");
        assert_eq!(settles.load(Ordering::SeqCst), 1, "after settling");
    }

    #[tokio::test]
    async fn an_edit_is_announced_before_anything_a_settle_against_it_fires() {
        let (mut runner, mut dispatched) = test_runner();
        let handle = memory_buffer(&runner, "hello");
        let window = open_window_on(&mut runner, handle.clone());
        runner.settle_widgets(window);
        while dispatched.try_recv().is_ok() {}
        let buffer = runner.env.buffers().get_from_handle(&handle);
        {
            let mut buffer = buffer.write();
            let change =
                Transaction::change(buffer.rope(), [(0, 0, Some("ab".into()))].into_iter());
            let epoch = buffer.history().mutation_epoch();
            let configured = runner.env.live_config().load();
            buffer.apply(change.changes(), epoch, configured.runtime.languages()).expect("applies");
        }

        runner.settle_widgets(window);

        let fired: Vec<TypeId> = std::iter::from_fn(|| dispatched.try_recv().ok())
            .filter_map(|msg| match msg {
                ServerMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                    Some(event.event_type())
                }
                _ => None,
            })
            .collect();
        let edited = fired.iter().position(|kind| *kind == TypeId::of::<BufferEdited>());
        let moved = fired.iter().position(|kind| *kind == TypeId::of::<SelectionChanged>());
        let in_order = matches!((edited, moved), (Some(edited), Some(moved)) if edited < moved);
        assert!(in_order, "the edit first: {fired:?}");
    }

    /// Draws nothing; something for a settle to remove.
    struct Poked;

    impl Renderable for Poked {
        type Mount = RenderOnly;

        fn render(&self, _area: Rect, _buf: &mut Buffer, _ctx: Ctx<'_, Of<Self>>) {}
    }

    /// Formats by putting `z` on a line of its own before the text.
    struct Prepend;

    impl Plugin for Prepend {
        type Requires = ();

        fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> anyhow::Result<()> {
            registrar.register_formatter("prepend");
            Ok(())
        }
    }

    impl Formatter for Prepend {
        fn format(
            &mut self,
            request: FormatRequest,
            reply: FormatReply,
            _: &mut CtxMut<'_, Global>,
        ) {
            let mut text = request.text;
            text.insert(0, "z\n");
            reply.formatted(text);
        }
    }

    #[tokio::test]
    async fn a_format_on_save_is_written_then_runs_and_every_window_follows_it() {
        // The format waits on the real clock, so a slow machine must not time it out.
        let mut editor = EditorConfig::default();
        editor.format.timeout = Duration::from_secs(3600);
        let env = runtime::env(editor);
        let mut catalogs = Catalogs::new();
        let mut actions = ActionRegistryBuilder::new();
        let mut keymaps = KeymapRegistry::default();
        let mut registry = Registry::default();
        let config = env.live_config().load().config.clone();
        let registrar =
            PluginRegistrar::new(&config, &mut actions, &mut keymaps, &mut catalogs, &mut registry);
        let plugin: Box<dyn RunnablePlugin> =
            Box::new(PluginWrapper::set_up(Prepend, registrar).expect("sets up"));
        let mut language = LanguageConfig::new("prepended");
        language.file_types = vec!["pre".into()];
        language.editor.format.formatter = Some("prepend".into());
        language.editor.format.on_save = Some(true);
        catalogs.catalog_mut::<LanguageConfig>().add(language).expect("added");
        let runtime = Arc::new(GlobalRuntime::new(&config.theme, catalogs).expect("runtime"));
        let (live_config, writer) = LiveConfig::new(Arc::clone(&config), Arc::clone(&runtime));
        let plugins =
            PluginRegistry::new(vec![plugin], &actions.finish().expect("actions"), &registry);
        let (tx, mut dispatched) = mpsc::unbounded_channel();
        let env = env.with_live_config(live_config);
        let mut runner = ServerRunner::new(env, writer, plugins.expect("owned"), tx, None).unwrap();

        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("a.pre");
        fs::write(&path, "a\n").expect("written");
        let buffer = BufferBuilder::new()
            .from_file(path.clone())
            .with_languages(runtime.languages())
            .build()
            .expect("buffer");
        let handle = runner.env.buffers().insert(buffer);
        let saving = open_window_on(&mut runner, handle.clone());
        let following = open_window_on(&mut runner, handle.clone());
        let shared = runner.env.buffers().get_from_handle(&handle);
        let then = ActionInvocation::new(ActionId::new("test.then"), ParamsSource::Unit, None);
        let bus = runner.bus();
        let factory = CtxFactory::new(&runner.env, &bus, &runner.windows);
        let window = &runner.windows.get(&saving).expect("open").window;
        factory.in_window(window, |ctx| {
            save::request_save(&shared, Some(AfterSave::new(saving, then)), ctx);
        });

        let mut followed = None;
        for handled in 0.. {
            assert!(handled < 100, "the save's `then` arrives within 100 messages");
            let msg = tokio::time::timeout(Duration::from_secs(10), dispatched.recv())
                .await
                .expect("the save's `then` arrives in time")
                .expect("the runner holds a sender");
            let formatted =
                matches!(msg, ServerMsg::Dispatch { message: DispatchMessage::OnLoop(_) });
            match msg {
                ServerMsg::Dispatch { message: DispatchMessage::Action { invocation, .. } }
                    if invocation.action() == ActionId::new("test.then") =>
                {
                    break;
                }
                msg => runner.handle_message(msg, &mut VecDeque::new(), &mut HashSet::new()).await,
            }
            if formatted {
                followed = Some(cursor(&runner, following));
            }
        }

        assert_eq!(fs::read_to_string(&path).expect("read"), "z\na\n");
        assert_eq!(followed, Some(2), "on the `a` as soon as the format applies");
    }
}
