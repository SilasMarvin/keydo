//! The protocol as it is spelled on the connection: the framing, the envelopes, the shapes
//! that arrive inside them, and the two vocabularies that have to be translated — positions,
//! which the wire counts in UTF-16, and documents, which it names by URI.

pub mod capabilities;
pub mod jsonrpc;
pub mod position;
pub mod progress;
pub mod transport;
pub mod uri;
pub mod workspace;
