pub mod action;
pub mod buffer;
pub mod error;
pub mod response;

use crate::action::Action;
use crate::buffer::BufferId;
use crate::error::Error;
use crate::response::Response;

pub type KeydoResult<T> = Result<T, Error>;

pub fn perform(id: Option<BufferId>, action: Action) -> KeydoResult<Response> {
    todo!()
}
