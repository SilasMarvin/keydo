pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;
}
