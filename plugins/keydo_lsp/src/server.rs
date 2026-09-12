//! Starting language servers and holding the connections.
//!
//! One process per (workspace root, server name), started the first time a buffer that needs
//! it is opened and shared by every later buffer. The connection is owned by a task; the
//! editor side holds only a channel, so nothing on the main loop ever waits on a server.

use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;

use serde_json::json;
use snafu::Snafu;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::config::ServerConfig;
use crate::jsonrpc::Message;
use crate::jsonrpc::RequestId;
use crate::transport;

#[derive(Debug, Snafu)]
pub enum StartError {
    #[snafu(display("No tokio runtime to drive the server connection"))]
    NoRuntime,

    #[snafu(display("Spawning {command}: {source}"))]
    Spawn { command: String, source: std::io::Error },

    #[snafu(display("{command} started without the pipes we asked for"))]
    MissingPipes { command: String },
}

/// Identifies a running server. Two workspaces open at once each get their own process.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ServerKey {
    root: PathBuf,
    name: String,
}

#[derive(Default)]
pub struct Servers {
    running: HashSet<ServerKey>,
}

impl Servers {
    /// Starts `name` for `root` if it is not already running. Returns whether a process was
    /// spawned, so callers can tell "already up" from "just started".
    pub fn ensure_started(
        &mut self,
        name: &str,
        config: &ServerConfig,
        root: &Path,
    ) -> Result<bool, StartError> {
        let key = ServerKey { root: root.to_path_buf(), name: name.to_string() };
        if self.running.contains(&key) {
            return Ok(false);
        }

        // Handlers run inside the daemon's runtime; if that ever stops being true, failing
        // here is better than the panic `tokio::spawn` would raise.
        let handle = tokio::runtime::Handle::try_current().map_err(|_| StartError::NoRuntime)?;

        let mut child = Command::new(&config.command)
            .args(&config.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| StartError::Spawn { command: config.command.clone(), source })?;

        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(StartError::MissingPipes { command: config.command.clone() });
        };

        let connection = transport::spawn(stdout, stdin);
        transport::drain_stderr(name.to_string(), stderr);

        let session = Session {
            name: name.to_string(),
            root: root.to_path_buf(),
            outgoing: connection.outgoing,
            incoming: connection.incoming,
        };
        handle.spawn(async move {
            session.run(child).await;
        });

        self.running.insert(key);
        Ok(true)
    }

    #[cfg(test)]
    fn is_running(&self, name: &str, root: &Path) -> bool {
        self.running.contains(&ServerKey { root: root.to_path_buf(), name: name.to_string() })
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.running.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.running.is_empty()
    }
}

/// Owns one server connection for its lifetime.
struct Session {
    name: String,
    root: PathBuf,
    outgoing: mpsc::UnboundedSender<Message>,
    incoming: mpsc::UnboundedReceiver<Message>,
}

const INITIALIZE_ID: i64 = 1;

impl Session {
    async fn run(mut self, mut child: tokio::process::Child) {
        if self.outgoing.send(self.initialize_request()).is_err() {
            tracing::error!(server = %self.name, "connection closed before initialize was sent");
            return;
        }

        while let Some(message) = self.incoming.recv().await {
            match message {
                Message::Response { id, result } if id == RequestId::Number(INITIALIZE_ID) => {
                    match result {
                        Ok(_) => {
                            tracing::info!(server = %self.name, root = %self.root.display(), "initialized");
                            let _ =
                                self.outgoing.send(Message::notification("initialized", json!({})));
                        }
                        Err(error) => {
                            tracing::error!(server = %self.name, "initialize failed: {}", error.message);
                            return;
                        }
                    }
                }
                Message::Request { id, method, .. } => {
                    // Every server request needs an answer or the server blocks waiting. Until
                    // the handled set grows, refuse by method-not-found rather than ignoring.
                    tracing::debug!(server = %self.name, "unhandled server request: {method}");
                    let _ = self.outgoing.send(Message::err(
                        id,
                        crate::jsonrpc::ResponseError {
                            code: -32601,
                            message: format!("{method} is not handled"),
                            data: None,
                        },
                    ));
                }
                Message::Notification { method, .. } => {
                    tracing::trace!(server = %self.name, "notification: {method}");
                }
                Message::Response { id, .. } => {
                    tracing::debug!(server = %self.name, "response to unknown request {id}");
                }
            }
        }

        // The server closed its output: it exited, or crashed.
        match child.try_wait() {
            Ok(Some(status)) => tracing::warn!(server = %self.name, "exited: {status}"),
            _ => tracing::warn!(server = %self.name, "connection closed"),
        }
    }

    fn initialize_request(&self) -> Message {
        Message::request(
            INITIALIZE_ID,
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": file_uri(&self.root),
                "capabilities": {},
                "clientInfo": { "name": "keydo" },
            }),
        )
    }
}

/// `file://` URI for a path. The protocol wants RFC 3986, so anything outside the unreserved
/// set is percent-encoded.
fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(*byte as char),
            b if b.is_ascii_alphanumeric() => uri.push(*b as char),
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_path_is_left_alone() {
        assert_eq!(file_uri(Path::new("/home/me/project")), "file:///home/me/project");
    }

    #[test]
    fn a_space_is_encoded() {
        assert_eq!(file_uri(Path::new("/my project")), "file:///my%20project");
    }

    #[test]
    fn non_ascii_is_percent_encoded_per_byte() {
        assert_eq!(file_uri(Path::new("/café")), "file:///caf%C3%A9");
    }

    #[tokio::test]
    async fn a_missing_binary_reports_rather_than_panicking() {
        let mut servers = Servers::default();
        let config =
            ServerConfig { command: "keydo-no-such-language-server".into(), args: Vec::new() };
        let result = servers.ensure_started("missing", &config, Path::new("."));
        assert!(matches!(result, Err(StartError::Spawn { .. })));
        assert!(servers.is_empty(), "a server that failed to spawn is not recorded as running");
    }

    #[tokio::test]
    async fn a_second_buffer_reuses_the_running_server() {
        // `cat` never answers initialize, which is fine: this is about the start bookkeeping.
        let mut servers = Servers::default();
        let config = ServerConfig { command: "cat".into(), args: Vec::new() };
        let root = Path::new(".");

        assert!(servers.ensure_started("cat", &config, root).expect("first start"));
        assert!(!servers.ensure_started("cat", &config, root).expect("second start"));
        assert_eq!(servers.len(), 1);
        assert!(servers.is_running("cat", root));
    }
}
