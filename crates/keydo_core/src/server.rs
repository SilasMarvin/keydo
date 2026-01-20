use std::path::PathBuf;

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
pub struct ServerSnapshot {
    pub id: ServerId,
    pub logging: LoggingInfo,
}

impl ServerSnapshot {
    pub fn new(id: ServerId, logging: LoggingInfo) -> Self {
        Self { id, logging }
    }
}
