//! The run loop that holds every window, buffer and plugin, running the
//! [`Editor`] an [`EditorBuilder`](crate::editor::EditorBuilder) built.
//!
//! An [`Engine`] handles one message at a time on its own task. Clients reach it through an
//! [`EngineHandle`]; it reaches the client showing each window through the [`WindowClient`] the
//! window was opened with.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;

use crossterm::event::Event as CrosstermEvent;
use ratatui::buffer::Buffer;
use snafu::IntoError;
use snafu::ResultExt;
use snafu::Snafu;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use crate::action::request::ActionRequest;
use crate::buffer::BufferId;
use crate::buffer::disk::DiskCheck;
use crate::buffer::store::BufferStore;
use crate::context::EngineEnv;
use crate::context::EngineParts;
use crate::dispatch::Delayed;
use crate::dispatch::DispatchMessage;
use crate::editor::Editor;
use crate::extensions::GlobalExtensions;
use crate::live_config::LiveConfig;
use crate::logging::LoggingConfig;
use crate::multiplexer::ClientEnv;
use crate::tui::widget::FocusEntry;
use crate::watch::FileWatcher;
use crate::window::CursorRenderInfo;
use crate::window::WindowId;

mod ordering;
mod runner;
mod watcher;

use runner::Runner;
use runner::RunnerError;

/// Makes the widget a new window opens on.
pub(crate) type SplashFactory = Arc<dyn Fn() -> FocusEntry + Send + Sync + 'static>;

/// What a [`WindowClient`] call returns: a future the engine awaits before it handles anything
/// else.
pub type ClientFuture<'a> = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'a>>;

/// How the engine reaches the client showing a window.
///
/// The engine awaits each call on its loop, so a client that is slow to answer holds up every
/// window. A call that fails is logged; the window stays open until it is closed.
pub trait WindowClient: Send + 'static {
    /// Shows `frame`, the whole window as it now stands.
    fn render(&mut self, frame: Frame) -> ClientFuture<'_>;

    /// Tells the client its window was closed from the editor, after the engine dropped it.
    fn exit(&mut self) -> ClientFuture<'_>;

    /// Writes `bytes` to the client's terminal as they are, such as an OSC 52 copy.
    fn write_terminal(&mut self, bytes: Vec<u8>) -> ClientFuture<'_>;
}

/// Which workspace server this is; `kdc` derives it from the workspace's path.
pub type ServerId = u64;

/// The server process an engine runs in, as a context reports it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ServerSnapshot {
    pub id: ServerId,
    pub logging: LoggingConfig,
}

impl ServerSnapshot {
    pub(crate) fn new(id: ServerId, logging: LoggingConfig) -> Self {
        Self { id, logging }
    }
}

/// A window drawn whole, for its [`WindowClient`] to show.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Frame {
    /// Every cell of the window, sized to it.
    pub cells: Buffer,
    /// Where the terminal's cursor goes, if the window shows one.
    pub cursor: Option<CursorRenderInfo>,
}

/// A window for [`EngineHandle::open_window`] to open.
pub struct WindowRequest {
    width: u16,
    height: u16,
    client: Box<dyn WindowClient>,
    client_env: ClientEnv,
    origin_window_id: Option<WindowId>,
    starting_action_requests: Vec<ActionRequest>,
}

impl WindowRequest {
    /// A `width` by `height` window that `client` shows.
    pub fn new(width: u16, height: u16, client: impl WindowClient) -> Self {
        Self {
            width,
            height,
            client: Box::new(client),
            client_env: ClientEnv::default(),
            origin_window_id: None,
            starting_action_requests: Vec::new(),
        }
    }

    /// The environment of the client's terminal, for the panes the window opens.
    pub fn with_client_env(self, client_env: ClientEnv) -> Self {
        Self { client_env, ..self }
    }

    /// The window this one was opened from, whose focused widget it starts from.
    pub fn with_origin(self, origin_window_id: WindowId) -> Self {
        Self { origin_window_id: Some(origin_window_id), ..self }
    }

    /// Actions to run in the window once it is open, in order.
    pub fn with_starting_actions(self, starting_action_requests: Vec<ActionRequest>) -> Self {
        Self { starting_action_requests, ..self }
    }
}

/// Why an [`Engine`] did not start.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum EngineStartError {
    /// The [`FileWatcher`]'s thread did not start.
    #[snafu(display("Could not start watching files"))]
    FileWatcher {
        #[snafu(implicit)]
        location: snafu::Location,
        source: io::Error,
    },

    /// The thread that looks at open files for changes on disk did not start.
    #[snafu(display("Could not start the thread that checks open files on disk"))]
    BufferWatcher {
        #[snafu(implicit)]
        location: snafu::Location,
        source: io::Error,
    },
}

/// Why an [`EngineHandle`] call did not reach the engine, or was refused.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum EngineError {
    /// The engine's loop has ended.
    #[snafu(display("Could not reach the engine, which has stopped"))]
    Stopped,

    /// The engine could not make the window, for the reason `source` gives.
    #[snafu(display("Could not open the window"))]
    WindowNotOpened {
        #[snafu(implicit)]
        location: snafu::Location,
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// What reaches the engine's loop from outside it, handled in the order it was sent.
pub(crate) enum EngineMsg {
    /// Stop after handling what was sent before it.
    Shutdown,
    /// Open a window for a client, replying with its id or why it did not open. `caller` is the
    /// span `open_window` was called in, such as the server's with the client's callback socket,
    /// which the engine's span for the open sits under.
    Open {
        request: WindowRequest,
        caller: tracing::Span,
        reply: oneshot::Sender<Result<WindowId, RunnerError>>,
    },
    /// A window to close, whose client has gone.
    CloseWindow {
        window_id: WindowId,
    },
    /// A terminal event from the client of a specific window.
    Input {
        window_id: WindowId,
        event: CrosstermEvent,
    },
    /// An action request from [`EngineHandle::dispatch_request_in`], which the
    /// engine resolves and validates before dispatching it.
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

/// What [`EngineHandle::open_window`] answers when the engine could not make the window.
fn window_not_opened(source: RunnerError) -> EngineError {
    let source: Box<dyn std::error::Error + Send + Sync> = Box::new(source);
    WindowNotOpenedSnafu.into_error(source)
}

/// The editor's run loop, holding every window, buffer and plugin.
///
/// Everything it handles runs on the task [`run`](Self::run) is awaited on, one message at a
/// time; what a message leads to is handled before the next message.
pub struct Engine {
    runner: Runner,
    rx: mpsc::UnboundedReceiver<EngineMsg>,
}

impl Engine {
    /// An engine for server `server` running `editor`, with no windows, and the handle to reach
    /// it by. `logging` is the log the installed subscriber writes, which the editor reports.
    ///
    /// # Errors
    ///
    /// When the file watcher, or the thread that looks at open files, cannot start.
    pub fn new(
        editor: Editor,
        server: ServerId,
        logging: LoggingConfig,
    ) -> Result<(Self, EngineHandle), EngineStartError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (live_config, live_config_writer) = LiveConfig::new(editor.config, editor.runtime);
        let env = EngineEnv::new(EngineParts {
            buffers: Arc::new(BufferStore::new()),
            live_config,
            actions: editor.actions,
            keymaps: editor.keymaps,
            render: editor.render,
            globals: GlobalExtensions::new(),
            server_snapshot: ServerSnapshot::new(server, logging),
            watcher: FileWatcher::new().context(FileWatcherSnafu)?,
            cwd: std::env::current_dir()
                .unwrap_or_else(|_| keydo_loader::config::fallback_base_dir()),
        });
        let runner =
            Runner::new(env, live_config_writer, editor.plugins, tx.clone(), editor.splash_factory)
                .context(BufferWatcherSnafu)?;
        Ok((Self { runner, rx }, EngineHandle { tx }))
    }

    /// Handles messages until [`EngineHandle::shutdown`], then writes the saves still queued.
    ///
    /// Returns only after `shutdown`: the engine holds a sender of its own, so dropping every
    /// [`EngineHandle`] does not end it.
    pub async fn run(self) {
        self.runner.run(self.rx).await;
    }
}

/// Reaches an [`Engine`] from any task. Each message is handled in the order it was sent.
///
/// Dropping every handle leaves the engine running; call [`shutdown`](Self::shutdown) to end
/// [`Engine::run`].
#[derive(Clone)]
pub struct EngineHandle {
    tx: mpsc::UnboundedSender<EngineMsg>,
}

impl EngineHandle {
    fn send(&self, msg: EngineMsg) -> Result<(), EngineError> {
        self.tx.send(msg).map_err(|_| EngineError::Stopped)
    }

    /// Opens the window `request` asks for, answering with its id once the engine has opened it.
    ///
    /// # Errors
    ///
    /// [`EngineError::WindowNotOpened`] if the window could not be made, or
    /// [`EngineError::Stopped`].
    pub async fn open_window(&self, request: WindowRequest) -> Result<WindowId, EngineError> {
        let (reply, opened) = oneshot::channel();
        self.send(EngineMsg::Open { request, caller: tracing::Span::current(), reply })?;
        let opened = opened.await.map_err(|_| EngineError::Stopped)?;
        opened.map_err(window_not_opened)
    }

    /// Hands `window_id` a terminal event from its client: crossterm's, reachable as
    /// `keydo_core::plugin::deps::ratatui::crossterm`.
    pub fn input(&self, window_id: WindowId, event: CrosstermEvent) -> Result<(), EngineError> {
        self.send(EngineMsg::Input { window_id, event })
    }

    /// Resolves `request` and runs it in `window_id`; one that fails is logged and shown there.
    pub fn dispatch_request_in(
        &self,
        window_id: WindowId,
        request: ActionRequest,
    ) -> Result<(), EngineError> {
        self.send(EngineMsg::DispatchAction { window_id, request })
    }

    /// Drops `window_id`, whose client has gone.
    pub fn close_window(&self, window_id: WindowId) -> Result<(), EngineError> {
        self.send(EngineMsg::CloseWindow { window_id })
    }

    /// Ends the loop once it has handled what was sent before this.
    pub fn shutdown(&self) -> Result<(), EngineError> {
        self.send(EngineMsg::Shutdown)
    }
}
