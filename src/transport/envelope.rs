use serde_json::Value;

use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// How DAP messages are wrapped on the wire.
///
/// The real 4D transport envelope is not yet verified (DESIGN.md §4.3,
/// Phase 0). These modes cover the leading hypotheses so the adapter can be
/// exercised against captures without code changes:
///
/// - `Raw`: each frame/line is a bare DAP JSON message.
/// - `DapField`: each frame is an envelope object carrying the DAP message
///   in a `DAP` field (object or JSON-encoded string), optionally with a
///   `channelId` and other 4D-specific fields that are ignored here.
/// - `Auto`: try `Raw` first, then `DapField`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnvelopeMode {
    #[default]
    Raw,
    DapField,
    Auto,
}

impl EnvelopeMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "raw" => Ok(Self::Raw),
            "dap-field" | "dap" => Ok(Self::DapField),
            "auto" => Ok(Self::Auto),
            other => Err(BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("unknown envelope mode '{other}' (expected raw|dap-field|auto)"),
            )),
        }
    }
}

const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Encode a DAP message for the wire in the given mode.
pub fn encode(mode: EnvelopeMode, message: &Message) -> Result<String> {
    let dap = serde_json::to_string(message)
        .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
    match mode {
        EnvelopeMode::Raw | EnvelopeMode::Auto => Ok(dap),
        EnvelopeMode::DapField => {
            // Minimal hypothesis: {"DAP": <message>} with no channel
            // allocation yet. Phase 0 must confirm channelId semantics.
            let envelope = serde_json::json!({ "DAP": dap });
            serde_json::to_string(&envelope)
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
        }
    }
}

/// Decode one received text frame into a DAP message.
pub fn decode(mode: EnvelopeMode, text: &str) -> Result<Message> {
    if text.len() > MAX_FRAME_BYTES {
        return Err(BridgeError::new(
            ErrorCode::TransportProtocolError,
            format!("frame exceeds {MAX_FRAME_BYTES} byte limit"),
        ));
    }
    let value: Value = serde_json::from_str(text).map_err(|e| {
        BridgeError::new(
            ErrorCode::TransportProtocolError,
            format!("invalid JSON frame: {e}"),
        )
    })?;

    let dap_value = match mode {
        EnvelopeMode::Raw => value,
        EnvelopeMode::DapField => extract_dap_field(&value).ok_or_else(|| {
            BridgeError::new(
                ErrorCode::TransportProtocolError,
                "envelope missing 'DAP' field",
            )
        })?,
        EnvelopeMode::Auto => {
            if looks_like_dap(&value) {
                value
            } else {
                extract_dap_field(&value).ok_or_else(|| {
                    BridgeError::new(
                        ErrorCode::TransportProtocolError,
                        "frame is neither a DAP message nor a recognized envelope",
                    )
                })?
            }
        }
    };

    serde_json::from_value(dap_value).map_err(|e| {
        BridgeError::new(
            ErrorCode::TransportProtocolError,
            format!("frame is not a valid DAP message: {e}"),
        )
    })
}

fn looks_like_dap(value: &Value) -> bool {
    value.get("seq").is_some()
        && value.get("type").is_some()
        && (value.get("command").is_some()
            || value.get("event").is_some()
            || value.get("request_seq").is_some())
}

fn extract_dap_field(envelope: &Value) -> Option<Value> {
    let field = envelope.get("DAP")?;
    match field {
        Value::String(s) => serde_json::from_str(s).ok(),
        other => Some(other.clone()),
    }
}
