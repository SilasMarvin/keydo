use std::fs;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;

use keydo_types::ClientEnv;
use keydo_types::CursorStyle;
use keydo_types::ServerId;
use keydo_types::WindowId;
use serde::Deserialize;
use serde::Serialize;

pub mod logging;
mod packed_cell;

fn user_id() -> libc::uid_t {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }
}

pub fn socket_path(server_id: ServerId) -> PathBuf {
    // Include the user tag in the filename to avoid cross-user socket collisions in shared temp.
    let mut path = std::env::temp_dir();
    path.push(format!("keydo-{}-{server_id}.sock", user_id()));
    path
}

/// Removes the socket at `path` if it is still the one `expected` describes, as observed before
/// connecting or immediately after binding. Errors unless `expected` is a socket this user owns.
pub fn remove_socket(path: &Path, expected: &fs::Metadata) -> io::Result<()> {
    if !expected.file_type().is_socket() || expected.uid() != user_id() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Refusing to remove {}", path.display()),
        ));
    }
    let current = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if current.file_type().is_socket()
        && current.dev() == expected.dev()
        && current.ino() == expected.ino()
    {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientEvent {
    Term(crossterm::event::Event),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerResponse<T> {
    Ok(T),
    Err(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderResult {
    pub payload: RenderPayload,
    pub cursor: Option<Cursor>,
}

/// The terminal cursor, at a cell of the screen.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Cursor {
    pub x: u16,
    pub y: u16,
    pub style: CursorStyle,
    pub blink: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum RenderPayload {
    Full { buffer: ratatui::buffer::Buffer },
    Diff { area: ratatui::layout::Rect, updates: Vec<BufferCellUpdate> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BufferCellUpdate {
    pub x: u16,
    pub y: u16,
    #[serde(with = "packed_cell")]
    pub cell: ratatui::buffer::Cell,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitRequest {
    pub width: u16,
    pub height: u16,
    pub callback_socket: PathBuf,
    pub client_env: ClientEnv,
    pub origin_window_id: Option<WindowId>,
    /// Action command lines to run in the new window, in order.
    pub starting_actions: Vec<String>,
}

#[tarpc::service]
pub trait KeydoServer {
    async fn init(request: InitRequest) -> ServerResponse<WindowId>;
    async fn handle_event(event: ClientEvent) -> ServerResponse<()>;
    async fn dispatch_action(window_id: WindowId, command_line: String) -> ServerResponse<()>;
}

#[tarpc::service]
pub trait KeydoClient {
    async fn render(render: RenderResult);
    async fn exit();
    async fn write_terminal(bytes: Vec<u8>);
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn cleanup_leaves_regular_files_and_replacement_listeners_alone() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("server.sock");
        fs::write(&path, "keep").unwrap();
        assert!(remove_socket(&path, &fs::symlink_metadata(&path).unwrap()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
        fs::remove_file(&path).unwrap();

        let _first = UnixListener::bind(&path).unwrap();
        let original = fs::symlink_metadata(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let _second = UnixListener::bind(&path).unwrap();
        remove_socket(&path, &original).unwrap();
        let current = fs::symlink_metadata(&path).unwrap();
        remove_socket(&path, &current).unwrap();
        assert!(!path.exists());
    }
}
