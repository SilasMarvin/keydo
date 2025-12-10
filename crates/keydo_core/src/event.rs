pub trait KeydoEvent: 'static {
    type Payload: Send + Sync + 'static;
}
