use std::path::PathBuf;

use crate::window::WindowId;

pub type ServerId = u64;

#[derive(Debug, Clone)]
pub struct LoggingInfo {
    pub path: PathBuf,
    pub filter: String,
}

impl LoggingInfo {
    pub fn new(path: PathBuf, filter: String) -> Self {
        Self { path, filter }
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ServerSnapshot {
    pub id: ServerId,
    pub logging: LoggingInfo,
}

impl ServerSnapshot {
    pub fn new(id: ServerId, logging: LoggingInfo) -> Self {
        Self { id, logging }
    }
}

#[derive(Debug, Clone)]
pub enum ServerAction {
    CloseWindow { id: WindowId },
    WriteTerminal(Vec<u8>),
}
