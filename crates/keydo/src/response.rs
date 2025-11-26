use crate::buffer::BufferId;

pub enum Response {
    CreatedBuffer(BufferId),
    ClosedBuffer(BufferId),
}
