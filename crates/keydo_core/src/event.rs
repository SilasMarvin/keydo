pub trait KeydoEvent: 'static {
    type Payload: 'static;
}
