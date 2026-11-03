//! JSON-RPC 2.0 envelopes, in the subset the language server protocol uses.

use gen_lsp_types::Notification;
use gen_lsp_types::Request;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// Correlates a request with its response. A server may echo it back as a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    String(String),
}

impl From<i64> for RequestId {
    fn from(value: i64) -> Self {
        Self::Number(value)
    }
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::String(s) => write!(f, "{s}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// Server asking us something.
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    /// Fire and forget, in either direction.
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: RequestId,
        result: Result<Value, ResponseError>,
    },
}

impl Message {
    pub fn request(id: impl Into<RequestId>, method: impl Into<String>, params: Value) -> Self {
        Self::Request { id: id.into(), method: method.into(), params }
    }

    pub fn notification(method: impl Into<String>, params: Value) -> Self {
        Self::Notification { method: method.into(), params }
    }

    pub fn ok(id: RequestId, result: Value) -> Self {
        Self::Response { id, result: Ok(result) }
    }

    pub fn err(id: RequestId, error: ResponseError) -> Self {
        Self::Response { id, result: Err(error) }
    }

    /// Asks `R` under `id`.
    pub fn ask<R: Request>(id: impl Into<RequestId>, params: R::Params) -> Self {
        Self::request(id, R::METHOD.as_str(), to_wire(params))
    }

    /// Tells `N`.
    pub fn tell<N: Notification>(params: N::Params) -> Self {
        Self::notification(N::METHOD.as_str(), to_wire(params))
    }

    /// Answers the `R` asked under `id`.
    pub fn answer<R: Request>(id: RequestId, result: R::Result) -> Self {
        Self::ok(id, to_wire(result))
    }
}

/// A protocol value as JSON; the protocol's types have no shape JSON cannot hold.
pub(crate) fn to_wire(value: impl Serialize) -> Value {
    serde_json::to_value(value).expect("protocol types serialize")
}

#[derive(Debug, Deserialize)]
struct Wire {
    #[allow(dead_code, reason = "parsed so a message missing it is refused")]
    jsonrpc: String,
    #[serde(default)]
    id: Option<RequestId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<ResponseError>,
}

const VERSION: &str = "2.0";

impl Serialize for Message {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        let mut wire = serializer.serialize_map(None)?;
        wire.serialize_entry("jsonrpc", VERSION)?;
        match self {
            Message::Request { id, method, params } => {
                wire.serialize_entry("id", id)?;
                wire.serialize_entry("method", method)?;
                wire.serialize_entry("params", params)?;
            }
            Message::Notification { method, params } => {
                wire.serialize_entry("method", method)?;
                wire.serialize_entry("params", params)?;
            }
            Message::Response { id, result } => {
                wire.serialize_entry("id", id)?;
                match result {
                    Ok(value) => wire.serialize_entry("result", value)?,
                    Err(error) => wire.serialize_entry("error", error)?,
                }
            }
        }
        wire.end()
    }
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = Wire::deserialize(deserializer)?;
        let params = wire.params.unwrap_or(Value::Null);
        match (wire.id, wire.method) {
            (Some(id), Some(method)) => Ok(Message::Request { id, method, params }),
            (None, Some(method)) => Ok(Message::Notification { method, params }),
            (Some(id), None) => {
                let result = match wire.error {
                    Some(error) => Err(error),
                    // A `null` result is a valid result, and serde folds it into `None`.
                    None => Ok(wire.result.unwrap_or(Value::Null)),
                };
                Ok(Message::Response { id, result })
            }
            (None, None) => Err(serde::de::Error::custom(
                "message has neither an id nor a method, so it is not a request, response, or \
                 notification",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use gen_lsp_types::InitializedNotification;
    use gen_lsp_types::InitializedParams;
    use gen_lsp_types::ShutdownRequest;
    use serde_json::json;

    use super::*;

    fn round_trip(message: &Message) -> Message {
        let encoded = serde_json::to_string(message).expect("serialize");
        serde_json::from_str(&encoded).expect("deserialize")
    }

    #[test]
    fn every_shape_round_trips() {
        let cases = [
            Message::request(1, "textDocument/hover", json!({"a": 1})),
            Message::notification("textDocument/didChange", json!({"b": 2})),
            Message::Response { id: RequestId::Number(1), result: Ok(json!({"contents": "hi"})) },
            Message::err(
                RequestId::Number(2),
                ResponseError { code: -32601, message: "method not found".into(), data: None },
            ),
        ];
        for case in cases {
            assert_eq!(round_trip(&case), case);
        }
    }

    #[test]
    fn a_typed_message_goes_out_under_its_types_method() {
        let asked = Message::ask::<ShutdownRequest>(2, ());
        let told = Message::tell::<InitializedNotification>(InitializedParams {});

        let answered = Message::answer::<ShutdownRequest>(RequestId::Number(2), ());

        assert_eq!(asked, Message::request(2, "shutdown", Value::Null));
        assert_eq!(told, Message::notification("initialized", json!({})));
        assert_eq!(answered, Message::ok(RequestId::Number(2), Value::Null));
    }

    #[test]
    fn a_null_or_absent_result_is_a_result_not_an_error() {
        for raw in [r#"{"jsonrpc":"2.0","id":7,"result":null}"#, r#"{"jsonrpc":"2.0","id":7}"#] {
            let decoded: Message = serde_json::from_str(raw).expect("decode");
            assert_eq!(
                decoded,
                Message::Response { id: RequestId::Number(7), result: Ok(Value::Null) },
                "{raw}"
            );
        }
    }

    #[test]
    fn a_server_request_is_not_mistaken_for_a_notification() {
        let decoded: Message =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":3,"method":"workspace/configuration"}"#)
                .expect("decode");
        assert!(matches!(decoded, Message::Request { .. }), "an id makes it a request");
    }

    #[test]
    fn a_string_id_survives() {
        let decoded: Message =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":"abc","result":1}"#).expect("decode");
        assert_eq!(
            decoded,
            Message::Response { id: RequestId::String("abc".into()), result: Ok(json!(1)) }
        );
    }

    #[test]
    fn a_message_that_names_no_protocol_version_is_rejected() {
        let decoded: Result<Message, _> = serde_json::from_str(r#"{"id":1,"result":1}"#);
        assert!(decoded.is_err(), "jsonrpc is required, not defaulted");
    }

    #[test]
    fn a_message_with_neither_id_nor_method_is_rejected() {
        let decoded: Result<Message, _> = serde_json::from_str(r#"{"jsonrpc":"2.0"}"#);
        assert!(decoded.is_err());
    }
}
