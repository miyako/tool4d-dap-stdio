use serde_json::json;

use tool4d_dap_stdio::dap::Message;
use tool4d_dap_stdio::transport::envelope::{self, EnvelopeMode};

#[test]
fn raw_roundtrip() {
    let msg = Message::request(1, "initialize", json!({ "clientID": "t" }));
    let text = envelope::encode(EnvelopeMode::Raw, &msg).unwrap();
    let decoded = envelope::decode(EnvelopeMode::Raw, &text).unwrap();
    assert_eq!(decoded.seq, 1);
    assert_eq!(decoded.command.as_deref(), Some("initialize"));
}

#[test]
fn dap_field_envelope_roundtrip() {
    let msg = Message::event(9, "stopped", json!({ "reason": "breakpoint" }));
    let text = envelope::encode(EnvelopeMode::DapField, &msg).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(value.get("DAP").is_some());
    let decoded = envelope::decode(EnvelopeMode::DapField, &text).unwrap();
    assert_eq!(decoded.event.as_deref(), Some("stopped"));
    assert_eq!(decoded.seq, 9);
}

#[test]
fn auto_detects_both() {
    let req = Message::request(3, "threads", serde_json::Value::Null);
    let raw = envelope::encode(EnvelopeMode::Raw, &req).unwrap();
    assert!(envelope::decode(EnvelopeMode::Auto, &raw).is_ok());

    let wrapped = envelope::encode(EnvelopeMode::DapField, &req).unwrap();
    let decoded = envelope::decode(EnvelopeMode::Auto, &wrapped).unwrap();
    assert_eq!(decoded.command.as_deref(), Some("threads"));
}

#[test]
fn rejects_garbage() {
    assert!(envelope::decode(EnvelopeMode::Raw, "not json").is_err());
    assert!(
        envelope::decode(
            EnvelopeMode::DapField,
            json!({"other": 1}).to_string().as_str()
        )
        .is_err()
    );
}
