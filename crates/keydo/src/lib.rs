use ahash::AHashMap;

pub mod action;
pub mod buffer;
mod config;
pub mod error;
pub mod response;

use crate::action::Action;
use crate::buffer::Buffer;
use crate::buffer::BufferId;
use crate::error::Error;
use crate::response::Response;

pub type KeydoResult<T> = Result<T, Error>;

pub struct Keydo {
    buffers: AHashMap<BufferId, Buffer>,
}

impl Keydo {
    pub fn perform(&mut self, id: Option<BufferId>, action: Action) -> KeydoResult<Response> {
        todo!()
    }
}
