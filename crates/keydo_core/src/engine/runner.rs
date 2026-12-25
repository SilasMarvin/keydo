use std::collections::HashSet;
use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::Event as CrosstermEvent;
use crossterm::event::KeyEventKind;
use keydo_stdx::error::with_causes;
use snafu::Location;
use snafu::OptionExt;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::ensure;
use snafu::location;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio::time::sleep_until;

use crate::action::ActionId;
use crate::action::invocation::ActionInvocation;
use crate::action::registry::ActionKind;
use crate::action::registry::WidgetDispatch;
use crate::action::request::ActionRequest;
use crate::action::request::ActionRequestError;
use crate::buffer::BufferId;
use crate::buffer::core::BufferBuilder;
use crate::buffer::core::BufferBuilderError;
use crate::buffer::disk::DiskCheck;
use crate::buffer::events::BufferClosed;
use crate::buffer::events::BufferEdit;
use crate::buffer::events::BufferEdited;
use crate::buffer::events::BufferModifiedChanged;
use crate::buffer::events::BufferRetargeted;
use crate::buffer::events::BufferSaved;
use crate::buffer::events::ModifiedChange;
use crate::buffer::save;
use crate::config::GlobalConfig;
use crate::context::CtxMut;
use crate::context::EngineEnv;
use crate::context::EventCtx;
use crate::context::Global;
use crate::context::WindowLookup;
use crate::context::factory::CtxFactory;
use crate::dispatch::ClientAction;
use crate::dispatch::Delayed;
use crate::dispatch::DispatchBus;
use crate::dispatch::DispatchMessage;
use crate::engine::EngineMsg;
use crate::engine::Frame;
use crate::engine::SplashFactory;
use crate::engine::WindowClient;
use crate::engine::WindowRequest;
use crate::engine::ordering::Next;
use crate::engine::ordering::ON_LOOP;
use crate::engine::ordering::RunnerDispatchSink;
use crate::engine::ordering::Sent;
use crate::engine::watcher::BufferWatcher;
use crate::event::AnyEvent;
use crate::keymap::BindingInvocation;
use crate::keymap::KeyChord;
use crate::live_config::LiveConfigWriter;
use crate::mode::ModeId;
use crate::multiplexer::ClientEnv;
use crate::notification::Notification;
use crate::notification::UserNotification;
use crate::plugin::PluginDispatchError;
use crate::plugin::dispatcher::PluginRegistry;
use crate::provider::AnyRequest;
use crate::runtime::GlobalRuntimeError;
use crate::settings::SettingChange;
use crate::term::TerminalEvent;
use crate::term::TerminalInputEvent;
use crate::tui::widget::WidgetId;
use crate::window::KeyOutcome;
use crate::window::PendingKeysSnapshot;
use crate::window::SETTLE_PASSES;
use crate::window::Window;
use crate::window::WindowClosed;
use crate::window::WindowCommandError;
use crate::window::WindowEventDispatchError;
use crate::window::WindowId;
use crate::window::WindowOp;
use crate::window::WindowOpened;
use crate::window::handle::ActiveWidget;

#[derive(Debug, Snafu)]
pub(crate) enum RunnerError {
    #[snafu(display("Could not find window {window_id}"))]
    UnknownWindow {
        window_id: WindowId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(transparent)]
    ActionRequest { source: ActionRequestError },

    #[snafu(display("The command line is empty, where an action id goes first"))]
    EmptyCommandLine {
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not find the action `{}`", action.as_str()))]
    UnknownAction {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not find where to dispatch the widget action `{}`", action.as_str()))]
    MissingDispatch {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Could not run the widget action `{}` on a {widget_name} in the mode `{}`",
        action.as_str(),
        mode.as_str()
    ))]
    WidgetActionWrongContext {
        action: ActionId,
        mode: ModeId,
        widget_name: &'static str,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Could not run `{}` on the widget {widget_id}, which is missing or not focusable",
        action.as_str()
    ))]
    MissingWidgetForAction {
        action: ActionId,
        widget_id: WidgetId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run the widget action `{}` on an attachment", action.as_str()))]
    AttachmentDispatch {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not find an attachment to run `{}` on", action.as_str()))]
    MissingAttachmentForAction {
        action: ActionId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display(
        "Could not run `{}` with a payload that is not a {expected}",
        action.as_str()
    ))]
    PayloadTypeMismatch {
        action: ActionId,
        expected: &'static str,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run the inline key binding"))]
    InlineKeybinding {
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not handle {event_name} in a plugin"))]
    PluginEvent {
        event_name: &'static str,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not dispatch to the plugin"))]
    PluginDispatch {
        #[snafu(source(from(PluginDispatchError, Box::new)))]
        source: Box<PluginDispatchError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(transparent)]
    WidgetEvent {
        #[snafu(source(from(WindowEventDispatchError, Box::new)))]
        source: Box<WindowEventDispatchError>,
    },

    #[snafu(display("Could not run `{}`", action.as_str()))]
    PluginAction {
        action: ActionId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run `{}`", action.as_str()))]
    WidgetAction {
        action: ActionId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not apply the window's queued commands"))]
    WindowCommands {
        #[snafu(source(from(WindowCommandError, Box::new)))]
        source: Box<WindowCommandError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not build the buffer"))]
    BuildBuffer {
        #[snafu(source(from(BufferBuilderError, Box::new)))]
        source: Box<BufferBuilderError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not send window {window_id} its frame"))]
    Render {
        window_id: WindowId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not tell window {window_id} to exit"))]
    Exit {
        window_id: WindowId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not run `{}`", action.as_str()))]
    Reconfigure {
        action: ActionId,
        #[snafu(source(from(GlobalRuntimeError, Box::new)))]
        source: Box<GlobalRuntimeError>,
        #[snafu(implicit)]
        location: Location,
    },
}

/// The engine's windows, by id.
#[derive(Default)]
pub(crate) struct Windows(AHashMap<WindowId, WindowState>);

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

pub(crate) struct WindowState {
    window: Window,
    client: Box<dyn WindowClient>,
}

pub(crate) struct Runner {
    env: EngineEnv,
    live_config: LiveConfigWriter,
    plugins: PluginRegistry,
    windows: Windows,
    dispatch_sink: Arc<RunnerDispatchSink>,
    shutting_down: bool,
    splash_factory: Option<SplashFactory>,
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

impl Runner {
    const MAX_BATCH: usize = 256;
    /// Dispatched messages handled between two paints, so a burst of reactions still draws.
    const PAINT_EVERY: usize = 256;
    /// How many sends deep a chain goes from a queued message before it gives way to the input.
    const MAX_DEPTH: usize = 1024;

    /// The standard path is [`EditorBuilder::build`](crate::editor::EditorBuilder::build), which
    /// validates that every plugin action has a loaded owner before constructing the
    /// [`PluginRegistry`] passed in here.
    pub(crate) fn new(
        env: EngineEnv,
        live_config: LiveConfigWriter,
        plugins: PluginRegistry,
        tx: mpsc::UnboundedSender<EngineMsg>,
        splash_factory: Option<SplashFactory>,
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

    /// Handles messages until `Shutdown`; everything sent from this task is
    /// handled before the next message that was queued.
    pub(crate) async fn run(self, rx: mpsc::UnboundedReceiver<EngineMsg>) {
        ON_LOOP.scope(self.dispatch_sink.loop_id, self.run_on_loop(rx)).await;
    }

    // The dispatch sink holds a sender for as long as the runner lives, so the channel never
    // closes and only `Shutdown` ends the loop.
    async fn run_on_loop(mut self, mut rx: mpsc::UnboundedReceiver<EngineMsg>) {
        loop {
            let mut batch = VecDeque::with_capacity(Self::MAX_BATCH);
            // What the loop sent is still to be handled, so the channel is read without waiting.
            if self.dispatch_sink.has_unhandled() {
                tokio::task::yield_now().await;
            } else {
                let Some(first) = rx.recv().await else { break };
                batch.push_back(first);
            }

            while batch.len() < Self::MAX_BATCH {
                let Ok(msg) = rx.try_recv() else { break };
                batch.push_back(msg);
            }

            self.run_batch(batch).await;

            if self.shutting_down {
                break;
            }
        }
        save::write_before_exit(self.env.buffers());
    }

    /// Handles `batch`, each message with everything it leads to before the next, then paints.
    async fn run_batch(&mut self, mut batch: VecDeque<EngineMsg>) {
        let mut render_windows = HashSet::new();
        let mut since_paint = 0;
        let mut give_way_at = Self::MAX_DEPTH;
        let mut gave_way = false;
        loop {
            match self.dispatch_sink.next(give_way_at) {
                Next::Sent(Sent { depth, message }) => {
                    since_paint += 1;
                    let msg = EngineMsg::Dispatch { message };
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
                        let msg = EngineMsg::Dispatch { message };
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
        msg: EngineMsg,
        batch: &mut VecDeque<EngineMsg>,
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
                tracing::error!("{}", with_causes(&err));
            }
        }
    }

    async fn handle_message(
        &mut self,
        msg: EngineMsg,
        batch: &mut VecDeque<EngineMsg>,
        render_windows: &mut HashSet<WindowId>,
    ) {
        match msg {
            EngineMsg::Shutdown => self.shutting_down = true,
            EngineMsg::Open { request, caller, reply } => {
                // The caller's span names the size and the client.
                let span = tracing::info_span!(parent: &caller, "engine_open");
                let _guard = span.enter();
                let WindowRequest {
                    width,
                    height,
                    client,
                    client_env,
                    origin_window_id,
                    starting_action_requests,
                } = request;
                let response =
                    match self.handle_init(width, height, client, client_env, origin_window_id) {
                        Ok(window_id) => {
                            for request in starting_action_requests {
                                batch.push_back(EngineMsg::DispatchAction { window_id, request });
                            }
                            Ok(window_id)
                        }
                        Err(err) => {
                            tracing::error!("Could not open a window: {}", with_causes(&err));
                            Err(err)
                        }
                    };
                let _ = reply.send(response);
            }
            EngineMsg::CloseWindow { window_id } => {
                self.close_window(window_id);
            }
            EngineMsg::Input { window_id, event } => {
                let span = tracing::info_span!("client_event", window_id = window_id);
                let _guard = span.enter();
                if let Err(err) = self.handle_term(window_id, event) {
                    tracing::error!("Could not handle the client's event: {}", with_causes(&err));
                }
                self.flush_buffer_events();
                if self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
            }
            EngineMsg::DispatchAction { window_id, request } => {
                let span = tracing::info_span!("action_request", window_id = window_id);
                let _guard = span.enter();
                let response = self.handle_action_request(window_id, request).await;
                self.flush_buffer_events();
                let should_render = response.is_ok();
                if let Err(err) = response {
                    tracing::warn!(window_id, "{}", with_causes(&err));
                }
                if should_render && self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
            }
            EngineMsg::Dispatch { message: DispatchMessage::Redraw } => {
                render_windows.extend(self.windows.ids());
            }
            EngineMsg::Dispatch { message: DispatchMessage::Configure(change) } => {
                let span = tracing::info_span!("configure", action = change.action().as_str());
                let _guard = span.enter();
                match self.configure(&change) {
                    Ok(true) => render_windows.extend(self.windows.ids()),
                    Ok(false) => {}
                    Err(err) => {
                        let message = with_causes(&err);
                        tracing::warn!("{message}");
                        self.bus().dispatch_event::<UserNotification>(Notification::error(message));
                    }
                }
            }
            EngineMsg::Dispatch { message: DispatchMessage::OnLoop(on_loop) } => {
                let _span = tracing::info_span!("on_loop", label = on_loop.label()).entered();
                self.windowless(|ctx, _| on_loop.run(ctx));
            }
            EngineMsg::Dispatch { message: DispatchMessage::Request(request) } => {
                self.serve(request);
            }
            EngineMsg::Dispatch { message: DispatchMessage::Event(event) } => {
                self.handle_event(&event, render_windows);
            }
            EngineMsg::Dispatch { message: DispatchMessage::Later(delayed) } => {
                self.schedule(delayed);
            }
            EngineMsg::TimerDue { delayed } => {
                if let Some(event) = delayed.into_event() {
                    self.handle_event(&event, render_windows);
                }
            }
            EngineMsg::Dispatch { message: DispatchMessage::Action { window_id, invocation } } => {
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
            EngineMsg::Dispatch {
                message: DispatchMessage::ClientAction { window_id, action },
            } => {
                let span = tracing::info_span!("window_client_action", window_id = window_id);
                let _guard = span.enter();
                if let Err(err) = self.handle_client_action(window_id, action).await {
                    tracing::error!(window_id, "{}", with_causes(&err));
                } else if self.windows.contains_key(&window_id) {
                    render_windows.insert(window_id);
                }
                self.flush_buffer_events();
            }
            EngineMsg::Disk { buffer_id, check } => self.settle_disk(buffer_id, check),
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
        tracing::error!(window_id, "{}", with_causes(err));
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
                    tracing::error!("{}", with_causes(&err));
                }
                // Any window could be showing what this was about.
                render_windows.extend(self.windows.ids());
            }
        }
        self.flush_buffer_events();
    }

    /// Hands `request` to the plugin that serves it, then follows what it did.
    fn serve(&mut self, request: AnyRequest) {
        self.windowless(|ctx, plugins| match plugins.plugin_mut_for_request(&request) {
            Some(plugin) => plugin.handle_request(request, ctx),
            None => tracing::error!("No plugin serves {request:?}; dropped it"),
        });
    }

    /// Runs `run` with no window, then applies the ops it queued and follows its buffer events.
    fn windowless(&mut self, run: impl FnOnce(&mut CtxMut<'_, Global>, &mut PluginRegistry)) {
        let bus = self.bus();
        let factory = CtxFactory::new(&self.env, &bus, &self.windows);
        let plugins = &mut self.plugins;
        let ((), queued) = factory.windowless(|ctx| run(ctx, plugins));
        // A failure is logged, with its window, where it happens.
        let _ = self.apply_queued_ops(queued);
        self.flush_buffer_events();
    }

    /// Queues `delayed` on the channel once it is due, behind whatever was sent before then.
    fn schedule(&self, delayed: Delayed) {
        let tx = self.dispatch_sink.tx.clone();
        tokio::spawn(async move {
            sleep_until(Instant::from_std(delayed.due())).await;
            if tx.send(EngineMsg::TimerDue { delayed }).is_err() {
                tracing::debug!("a timer came due after the run loop had gone");
            }
        });
    }

    fn handle_init(
        &mut self,
        width: u16,
        height: u16,
        client: Box<dyn WindowClient>,
        client_env: ClientEnv,
        origin_window_id: Option<WindowId>,
    ) -> Result<WindowId, RunnerError> {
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
        self.windows.insert(window_id, WindowState { window, client });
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

    async fn handle_action_request(
        &mut self,
        window_id: WindowId,
        request: ActionRequest,
    ) -> Result<(), RunnerError> {
        let invocation = match request.resolve(self.env.actions()) {
            Ok(Some(invocation)) => invocation,
            Ok(None) => return self.reject_action_request(EmptyCommandLineSnafu.build()),
            Err(err) => {
                if let Some(help) = err.help() {
                    self.notify(Notification::info(help.trim_end()));
                    return Ok(());
                }
                return self.reject_action_request(err.into());
            }
        };
        let dispatch = self.bus();
        self.run_sent_action(window_id, &invocation, &dispatch)
    }

    /// Tells the user why a request that never reached an action was refused.
    fn reject_action_request(&self, err: RunnerError) -> Result<(), RunnerError> {
        self.notify_error(with_causes(&err));
        Err(err)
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
            self.notify_error(with_causes(&err));
            return Err(err);
        }
        Ok(())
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
                    let err = match err {
                        PluginDispatchError::EventHandlerFailed { event_name, source, .. } => {
                            RunnerError::PluginEvent { event_name, source, location: location!() }
                        }
                        err => RunnerError::PluginDispatch {
                            source: Box::new(err),
                            location: location!(),
                        },
                    };
                    // The first is returned for the caller to report; each later one is logged.
                    match failure {
                        None => failure = Some(err),
                        Some(_) => tracing::error!("{}", with_causes(&err)),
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
                tracing::error!(
                    "Could not deliver the event in window {window_id}: {}",
                    with_causes(&err)
                );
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
                    tracing::error!(
                        "Could not apply the queued commands in window {window_id}: {}",
                        with_causes(&err)
                    );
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

    /// Drops a window and announces it once, returning its client; a window already removed is
    /// not announced again.
    fn close_window(&mut self, window_id: WindowId) -> Option<Box<dyn WindowClient>> {
        let mut closed = self.windows.remove(&window_id)?;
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
        Some(closed.client)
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
    ) -> Result<(ratatui::buffer::Buffer, Option<crate::window::CursorRenderInfo>), RunnerError>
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
        let window_state =
            self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
        let frame = Frame { cells: buffer, cursor };
        window_state.client.render(frame).await.context(RenderSnafu { window_id })?;
        Ok(())
    }

    async fn handle_client_action(
        &mut self,
        origin_window_id: WindowId,
        client_action: ClientAction,
    ) -> Result<(), RunnerError> {
        match client_action {
            ClientAction::CloseWindow { id: window_id } => {
                // A second close for a window already gone is a benign race.
                let Some(mut client) = self.close_window(window_id) else {
                    tracing::debug!(window_id, "close dropped: window gone");
                    return Ok(());
                };
                client.exit().await.context(ExitSnafu { window_id })?;
            }
            ClientAction::WriteTerminal(bytes) => {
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
        let Some(window_state) = self.windows.get_mut(&origin_window_id) else {
            tracing::warn!(
                window_id = origin_window_id,
                "Terminal write addressed to a window that no longer exists"
            );
            return;
        };

        if let Err(err) = window_state.client.write_terminal(bytes).await {
            tracing::error!(
                window_id = origin_window_id,
                "Could not send a terminal write to the client: {}",
                with_causes(&*err)
            );
        }
    }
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

mod input;
#[cfg(test)]
mod tests;
