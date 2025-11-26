use ropey::Rope;
use url::Url;

pub type BufferId = u64;

pub struct Buffer {
    id: BufferId,
    uri: Url,
    rope: Rope,
    // TODO: Some optional state like a transaction, etc...
}
