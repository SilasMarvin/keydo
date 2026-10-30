//! `client/registerCapability` and its undoing: features a server turns on after the handshake.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct RegistrationParams {
    pub registrations: Vec<Registration>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub id: String,
    pub method: String,
    #[serde(default)]
    pub register_options: Value,
}

#[derive(Debug, Deserialize)]
pub struct UnregistrationParams {
    // The protocol's own spelling.
    #[serde(alias = "unregistrations")]
    pub unregisterations: Vec<Unregistration>,
}

#[derive(Debug, Deserialize)]
pub struct Unregistration {
    pub id: String,
}
