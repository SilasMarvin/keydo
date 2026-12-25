use std::io::Stdout;
use std::io::Write;
use std::io::{self};
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use crossterm::cursor::MoveTo;
use crossterm::cursor::SetCursorStyle;
use crossterm::cursor::Show;
use crossterm::event::Event;
use crossterm::event::poll;
use crossterm::event::read;
use crossterm::execute;
use crossterm::style::Print;
use futures::StreamExt;
use keydo_loader::config::fallback_base_dir;
use keydo_loader::find_workspace_in;
use keydo_server_common::ClientEvent;
use keydo_server_common::Cursor;
use keydo_server_common::InitRequest;
use keydo_server_common::KeydoClient;
use keydo_server_common::KeydoServerClient;
use keydo_server_common::RenderPayload;
use keydo_server_common::RenderResult;
use keydo_server_common::ServerResponse;
use keydo_server_common::remove_socket;
use keydo_server_common::socket_path;
use keydo_stdx::error::with_causes;
use keydo_types::ClientEnv;
use keydo_types::CursorStyle;
use keydo_types::ServerId;
use keydo_types::WindowId;
use ratatui::Terminal;
use ratatui::prelude::CrosstermBackend;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use tarpc::client;
use tarpc::context;
use tarpc::serde_transport;
use tarpc::server::Channel;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_serde::formats::MessagePack;

use crate::file_arg::FileArg;
use crate::utils::spawn_detached_keydo_server;

/// How long a server gets to accept connections once `kdc` has started it.
const SERVER_START_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Snafu)]
pub enum RunError {
    #[snafu(display("Could not connect to the editor server"))]
    ConnectingToUnixStream {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not start the editor server `{}`", crate::editor::EDITOR))]
    SpawningKeydoUserInstance {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not send the request to the editor server"))]
    Rpc {
        source: tarpc::client::RpcError,
        #[snafu(implicit)]
        location: Location,
    },

    /// See [`RunError::advice`].
    #[snafu(display("Could not open a window on the editor server"))]
    InitRpc {
        source: tarpc::client::RpcError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not read a terminal event"))]
    CrosstermEvent {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not set up the callback socket"))]
    CallbackSocket {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not draw to the terminal"))]
    DrawTerminal {
        source: io::Error,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(whatever, display("{message}"))]
    Generic {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

impl RunError {
    /// What the user can do about this error, printed after its causes.
    pub fn advice(&self) -> Option<&'static str> {
        match self {
            Self::InitRpc { .. } => Some(
                "This usually means the running server is from an incompatible build; save your \
                 work and close all clients for this workspace before retrying.",
            ),
            _ => None,
        }
    }
}

enum ClientPush {
    Render(RenderResult),
    Exit,
    /// Raw bytes to write to this client's terminal. See
    /// [`KeydoClient::write_terminal`].
    Terminal(Vec<u8>),
    /// The callback connection died.
    Fatal(String),
}

enum InputMsg {
    Event(crossterm::event::Event),
    Error(io::Error),
}

#[derive(Clone, Copy)]
enum ConnectMode {
    ConnectOnly,
    SpawnIfMissing,
}

#[derive(Clone)]
struct ClientCallback {
    push_tx: mpsc::Sender<ClientPush>,
}

impl KeydoClient for ClientCallback {
    async fn render(self, _: context::Context, render: RenderResult) {
        let _ = self.push_tx.send(ClientPush::Render(render)).await;
    }

    async fn exit(self, _: context::Context) {
        let _ = self.push_tx.send(ClientPush::Exit).await;
    }

    async fn write_terminal(self, _: context::Context, bytes: Vec<u8>) {
        let _ = self.push_tx.send(ClientPush::Terminal(bytes)).await;
    }
}

/// Write server-supplied bytes to this client's terminal.
///
/// Closes any open synchronized update first. [`draw`] has early returns that leave one open, and
/// a terminal honouring DEC 2026 would buffer an escape until the block ends instead of acting on
/// it.
fn write_terminal(state: &mut ClientRenderState, bytes: &[u8]) -> Result<(), RunError> {
    end_sync(state)?;

    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes).context(DrawTerminalSnafu)?;
    stdout.flush().context(DrawTerminalSnafu)?;
    Ok(())
}

fn draw(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    state: &mut ClientRenderState,
    render: RenderResult,
) -> Result<(), RunError> {
    let RenderResult { payload, cursor } = render;

    match &payload {
        RenderPayload::Full { buffer } => {
            state.buffer = Some(buffer.clone());
        }
        RenderPayload::Diff { area, updates } => {
            let Some(buffer) = state.buffer.as_mut() else {
                tracing::warn!("Dropping render diff: no local buffer initialized");
                return Ok(());
            };
            if buffer.area != *area {
                tracing::warn!(
                    "Dropping render diff: area mismatch (local {:?}, diff {:?})",
                    buffer.area,
                    area
                );
                return Ok(());
            }
            for update in updates {
                if let Some(cell) = buffer.cell_mut((update.x, update.y)) {
                    *cell = update.cell.clone();
                }
            }
        }
    }

    let Some(buffer) = state.buffer.as_ref() else {
        tracing::warn!("Skipping render: no local buffer initialized");
        return Ok(());
    };

    terminal.draw(|frame| paint(frame.buffer_mut(), buffer)).context(DrawTerminalSnafu)?;

    apply_cursor(&cursor)?;
    state.cursor = cursor;
    end_sync(state)?;

    Ok(())
}

/// Copies the server's `screen` into the terminal's `frame` as far as both reach, leaving the
/// frame its own size: right after a resize the server's last screen can be for the old size.
fn paint(frame: &mut ratatui::buffer::Buffer, screen: &ratatui::buffer::Buffer) {
    let shared = frame.area.intersection(screen.area);
    if shared.is_empty() {
        return;
    }
    let width = usize::from(shared.width);
    for y in shared.top()..shared.bottom() {
        let (to, from) = (frame.index_of(shared.x, y), screen.index_of(shared.x, y));
        frame.content[to..to + width].clone_from_slice(&screen.content[from..from + width]);
    }
}

/// Terminal synchronized output (DEC 2026). A multiplexer that honours it will not composite
/// a half-updated pane: everything between begin and end is presented as one frame.
fn begin_sync(state: &mut ClientRenderState) -> Result<(), RunError> {
    if !state.sync_open {
        execute!(std::io::stdout(), Print("\x1b[?2026h")).context(DrawTerminalSnafu)?;
        state.sync_open = true;
    }
    Ok(())
}

fn end_sync(state: &mut ClientRenderState) -> Result<(), RunError> {
    if state.sync_open {
        execute!(std::io::stdout(), Print("\x1b[?2026l")).context(DrawTerminalSnafu)?;
        state.sync_open = false;
    }
    Ok(())
}

fn apply_cursor(cursor: &Option<Cursor>) -> Result<(), RunError> {
    let Some(cursor) = cursor else {
        return Ok(());
    };

    let style = match (cursor.style, cursor.blink) {
        (CursorStyle::Block, true) => SetCursorStyle::BlinkingBlock,
        (CursorStyle::Block, false) => SetCursorStyle::SteadyBlock,
        (CursorStyle::Underline, true) => SetCursorStyle::BlinkingUnderScore,
        (CursorStyle::Underline, false) => SetCursorStyle::SteadyUnderScore,
        (CursorStyle::Bar, true) => SetCursorStyle::BlinkingBar,
        (CursorStyle::Bar, false) => SetCursorStyle::SteadyBar,
    };

    execute!(std::io::stdout(), Show, style, MoveTo(cursor.x, cursor.y))
        .context(DrawTerminalSnafu)?;

    Ok(())
}

fn start_callback_server(callback_path: &Path) -> Result<mpsc::Receiver<ClientPush>, RunError> {
    let listener = UnixListener::bind(callback_path).context(CallbackSocketSnafu)?;
    let (push_tx, push_rx) = mpsc::channel(16);
    let callback = ClientCallback { push_tx };

    tokio::spawn(async move {
        let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
        loop {
            let Ok((stream, _addr)) = listener.accept().await else {
                break;
            };
            let transport =
                serde_transport::new(codec_builder.new_framed(stream), MessagePack::default());
            let server = tarpc::server::BaseChannel::with_defaults(transport);
            let callback = callback.clone();
            tokio::spawn(async move {
                let mut requests = server.requests();
                while let Some(result) = requests.next().await {
                    match result {
                        Ok(request) => {
                            let serve = callback.clone().serve();
                            tokio::spawn(request.execute(serve));
                        }
                        Err(err) => {
                            let message = format!(
                                "Could not read from the callback connection: {}",
                                with_causes(&err)
                            );
                            tracing::error!("{message}");
                            let _ = callback.push_tx.send(ClientPush::Fatal(message)).await;
                            break;
                        }
                    }
                }
            });
        }
    });

    Ok(push_rx)
}

async fn get_client(server_id: ServerId, mode: ConnectMode) -> Result<KeydoServerClient, RunError> {
    let codec_builder = tokio_util::codec::LengthDelimitedCodec::builder();
    let socket_path = socket_path(server_id);
    let existing = std::fs::symlink_metadata(&socket_path).ok();

    match UnixStream::connect(&socket_path).await {
        Ok(conn) => Ok(KeydoServerClient::new(
            client::Config::default(),
            serde_transport::new(codec_builder.new_framed(conn), MessagePack::default()),
        )
        .spawn()),
        Err(err) => match mode {
            ConnectMode::ConnectOnly => Err(err).context(ConnectingToUnixStreamSnafu),
            ConnectMode::SpawnIfMissing => {
                match err.kind() {
                    io::ErrorKind::NotFound => {}
                    io::ErrorKind::ConnectionRefused => {
                        if let Some(existing) = existing {
                            remove_socket(&socket_path, &existing)
                                .context(ConnectingToUnixStreamSnafu)?;
                        }
                    }
                    _ => return Err(err).context(ConnectingToUnixStreamSnafu),
                }

                spawn_detached_keydo_server(server_id).context(SpawningKeydoUserInstanceSnafu)?;

                // Wait for the server to bind its socket.
                let deadline = Instant::now() + SERVER_START_TIMEOUT;
                let mut delay = Duration::ZERO;
                let conn = loop {
                    let now = Instant::now();
                    match UnixStream::connect(&socket_path).await {
                        Ok(conn) => break conn,
                        Err(e) if now >= deadline => {
                            return Err(e).context(ConnectingToUnixStreamSnafu);
                        }
                        Err(_) => {}
                    }
                    delay += Duration::from_millis(2);
                    tokio::time::sleep_until(deadline.min(now + delay)).await;
                };
                Ok(KeydoServerClient::new(
                    client::Config::default(),
                    serde_transport::new(codec_builder.new_framed(conn), MessagePack::default()),
                )
                .spawn())
            }
        },
    }
}

fn workspace_root_for_files(files: Option<&[FileArg]>) -> Result<PathBuf, RunError> {
    let root = match files {
        Some(files) if !files.is_empty() => {
            let mut resolved_root: Option<PathBuf> = None;
            for file in files {
                let path = &file.path;
                let parent = if path.is_dir() {
                    path.as_path()
                } else {
                    path.parent().unwrap_or(path.as_path())
                };
                let (root, _fallback) = find_workspace_in(parent);
                if let Some(existing) = &resolved_root {
                    if existing != &root {
                        tracing::warn!(
                            "Files span multiple workspaces; using {:?} for server selection.",
                            existing
                        );
                        break;
                    }
                } else {
                    resolved_root = Some(root);
                }
            }
            resolved_root
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| fallback_base_dir()))
        }
        _ => {
            let cwd = std::env::current_dir().unwrap_or_else(|_| fallback_base_dir());
            let (root, _fallback) = find_workspace_in(cwd);
            root
        }
    };

    Ok(root)
}

/// The server for the workspace at `root`, the same for each client that names that path.
fn server_id_for_workspace(root: &Path) -> ServerId {
    let hash = blake3::hash(root.to_string_lossy().as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&hash.as_bytes()[..8]);
    ServerId::new(u64::from_le_bytes(bytes))
}

pub async fn dispatch_action_command_line(
    server_id: ServerId,
    window_id: WindowId,
    command_line: String,
) -> Result<(), RunError> {
    let client = get_client(server_id, ConnectMode::ConnectOnly).await?;

    if let ServerResponse::Err(e) = client
        .dispatch_action(context::current(), window_id, command_line)
        .await
        .context(RpcSnafu)?
    {
        return Err(RunError::Generic { message: e, source: None });
    }

    Ok(())
}

pub async fn run(
    server_id: Option<ServerId>,
    files: Option<Vec<FileArg>>,
    action: Option<String>,
    origin_window_id: Option<WindowId>,
    mut terminal: Terminal<CrosstermBackend<Stdout>>,
) -> Result<(), RunError> {
    let callbacks = tempfile::tempdir().context(CallbackSocketSnafu)?;
    let callback_socket = callbacks.path().join("client.sock");
    let mut push_rx = start_callback_server(&callback_socket)?;
    let resolved_server_id = match server_id {
        Some(server_id) => server_id,
        None => {
            let root = workspace_root_for_files(files.as_deref())?;
            server_id_for_workspace(&root)
        }
    };
    let client = get_client(resolved_server_id, ConnectMode::SpawnIfMissing).await?;

    // The first poll installs crossterm's SIGWINCH handler, so a resize after the size is measured
    // is queued for the input loop. Rex resizes a new float just after starting its program.
    poll(Duration::ZERO).context(CrosstermEventSnafu)?;
    let (terminal_width, terminal_height) =
        crossterm::terminal::size().whatever_context("Could not read the terminal size")?;

    let mut starting_actions = Vec::new();
    for file in files.iter().flatten() {
        starting_actions.push(
            file.open_command()
                .with_whatever_context(|_| format!("Could not open {}", file.path.display()))?,
        );
    }
    starting_actions.extend(action);
    let init_request = InitRequest {
        width: terminal_width,
        height: terminal_height,
        callback_socket,
        client_env: ClientEnv::from_iter(std::env::vars_os()),
        origin_window_id,
        starting_actions,
    };
    match client.init(context::current(), init_request).await.context(InitRpcSnafu)? {
        ServerResponse::Ok(_window_id) => {}
        ServerResponse::Err(e) => {
            return Err(RunError::Generic { message: e, source: None });
        }
    }

    let mut render_state = ClientRenderState { buffer: None, cursor: None, sync_open: false };

    // Wait for the first frame specifically: a terminal write can arrive before it (a plugin
    // yanking during setup), and consuming it here as "the initial render" would leave the client
    // running with nothing painted.
    loop {
        match push_rx.recv().await {
            Some(ClientPush::Render(render)) => {
                draw(&mut terminal, &mut render_state, render)?;
                break;
            }
            Some(ClientPush::Terminal(bytes)) => {
                write_terminal(&mut render_state, &bytes)?;
            }
            Some(ClientPush::Exit) => return Ok(()),
            Some(ClientPush::Fatal(message)) => {
                return Err(RunError::Generic { message, source: None });
            }
            None => {
                return Err(RunError::Generic {
                    message: "Callback channel closed before initial render".to_string(),
                    source: None,
                });
            }
        }
    }

    let (input_tx, mut input_rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        loop {
            match read() {
                Ok(event) => {
                    let _ = input_tx.send(InputMsg::Event(event));
                }
                Err(err) => {
                    let _ = input_tx.send(InputMsg::Error(err));
                    break;
                }
            }
        }
    });

    loop {
        // Biased, input first: a pending `Resize` must reach the server before we paint
        // anything queued behind it, so the next frame we draw is laid out for the size the
        // terminal actually has.
        tokio::select! {
            biased;

            Some(msg) = input_rx.recv() => {
                match msg {
                    InputMsg::Event(event) => {
                        if matches!(event, Event::Resize(..)) {
                            begin_sync(&mut render_state)?;
                        }
                        let res = client
                            .handle_event(context::current(), ClientEvent::Term(event))
                            .await
                            .context(RpcSnafu)?;

                        if let ServerResponse::Err(e) = res {
                            return Err(RunError::Generic { message: e, source: None });
                        }
                    }
                    InputMsg::Error(err) => {
                        return Err(err).context(CrosstermEventSnafu);
                    }
                }
            }
            Some(push) = push_rx.recv() => {
                match push {
                    ClientPush::Render(render) => {
                        draw(&mut terminal, &mut render_state, render)?;
                    }
                    ClientPush::Terminal(bytes) => {
                        write_terminal(&mut render_state, &bytes)?;
                    }
                    ClientPush::Exit => break,
                    ClientPush::Fatal(message) => {
                        return Err(RunError::Generic { message, source: None });
                    }
                }
            }
        }
    }

    Ok(())
}
struct ClientRenderState {
    buffer: Option<ratatui::buffer::Buffer>,
    cursor: Option<Cursor>,
    sync_open: bool,
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    use super::*;

    #[test]
    fn a_workspace_keeps_its_server() {
        let root = Path::new("/home/someone/project");
        assert_eq!(server_id_for_workspace(root), server_id_for_workspace(root));
        assert_ne!(server_id_for_workspace(root), server_id_for_workspace(Path::new("/other")));
        // Sockets are named by this number, so a new kdc must still find a running server.
        assert_eq!(server_id_for_workspace(root), ServerId::new(11348433358100767857));
    }

    /// A screen `width` by `height` of `symbol`.
    fn screen(width: u16, height: u16, symbol: &str) -> Buffer {
        let mut screen = Buffer::empty(Rect::new(0, 0, width, height));
        for cell in &mut screen.content {
            cell.set_symbol(symbol);
        }
        screen
    }

    #[test]
    fn a_screen_from_before_a_resize_paints_what_fits() {
        let mut terminal = Terminal::new(TestBackend::new(92, 4)).expect("a terminal");
        terminal.draw(|frame| paint(frame.buffer_mut(), &screen(92, 4, "a"))).expect("drawn");

        terminal.draw(|frame| paint(frame.buffer_mut(), &screen(229, 4, "b"))).expect("drawn");

        let shown = terminal.backend().buffer();
        assert_eq!(shown.area, Rect::new(0, 0, 92, 4), "the terminal keeps its own size");
        assert_eq!(shown[(91, 3)].symbol(), "b");
    }

    #[test]
    fn a_terminal_with_no_columns_paints_nothing() {
        let mut frame = Buffer::empty(Rect::new(0, 0, 0, 4));

        paint(&mut frame, &screen(10, 4, "d"));

        assert!(frame.content.is_empty());
    }

    #[test]
    fn a_screen_smaller_than_the_terminal_leaves_the_rest_blank() {
        let mut terminal = Terminal::new(TestBackend::new(10, 3)).expect("a terminal");

        terminal.draw(|frame| paint(frame.buffer_mut(), &screen(4, 2, "c"))).expect("drawn");

        let shown = terminal.backend().buffer();
        assert_eq!(shown[(3, 1)].symbol(), "c");
        assert_eq!(shown[(9, 2)].symbol(), " ");
    }
}
