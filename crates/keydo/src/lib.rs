use std::fs;
use std::path::Path;
use std::path::PathBuf;

use ahash::AHashMap;
use snafu::ResultExt;

pub mod action;
pub mod buffer;
mod config;
pub mod response;

use crate::action::Action;
use crate::buffer::Buffer;
use crate::buffer::BufferId;
use crate::config::ConfigManager;
use crate::response::Response;

use snafu::prelude::*;

#[derive(Debug, Snafu)]
pub enum Error {
    #[snafu(display("File not found: {path:?}"))]
    ReadingFile {
        #[snafu(implicit)]
        location: snafu::Location,
        source: std::io::Error,
        path: PathBuf,
    },

    #[snafu(whatever, display("{message}"))]
    Whatever {
        message: String,
        #[snafu(source(from(Box<dyn std::error::Error>, Some)))]
        source: Option<Box<dyn std::error::Error>>,
    },
}

pub type KeydoResult<T> = Result<T, Error>;

pub struct Keydo {
    buffers: AHashMap<BufferId, Buffer>,
    config_manager: ConfigManager,
}

impl Keydo {
    pub async fn new<P: AsRef<Path> + Into<PathBuf>>(config_wasm_path: P) -> KeydoResult<Self> {
        let bytes = fs::read(&config_wasm_path)
            .with_context(|_| ReadingFileSnafu { path: config_wasm_path.into() })?;
        let config_manager = ConfigManager::new(&bytes).await;

        Ok(Self { buffers: AHashMap::new(), config_manager })
    }

    pub async fn perform(&mut self, id: Option<BufferId>, action: Action) -> KeydoResult<Response> {
        todo!()
    }
}
