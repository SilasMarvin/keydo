use crate::Keydo;

#[derive(Default)]
pub struct KeydoBuilder {}

impl KeydoBuilder {
    pub fn build(&self) -> Keydo {
        Keydo {}
    }
}
