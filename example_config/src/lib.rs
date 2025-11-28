mod bindings;

pub struct Plugin {};

impl bindings::exports::keydo::config::config::Guest for Plugin {
    fn init() -> () {
        todo!()
    }
}

crate::bindings::export!(Plugin with_types_in bindings);
