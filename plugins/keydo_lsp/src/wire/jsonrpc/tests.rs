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
