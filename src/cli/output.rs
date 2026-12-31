use serde_json::Value;

use crate::core::errors::{BridgeError, ErrorCode};

/// Stable JSON response envelope (DESIGN.md §10.1).
pub const SCHEMA_VERSION: u32 = 1;

pub struct Envelope {
    pub command: String,
    pub session_id: Option<String>,
    pub data: Option<Value>,
    pub error: Option<EnvelopeError>,
}

#[derive(serde::Serialize)]
pub struct EnvelopeError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl Envelope {
    pub fn ok(command: &str, session_id: Option<String>, data: Value) -> Self {
        Self {
            command: command.to_string(),
            session_id,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(command: &str, session_id: Option<String>, e: &BridgeError) -> Self {
        Self {
            command: command.to_string(),
            session_id,
            data: None,
            error: Some(EnvelopeError {
                code: e.code.as_str().to_string(),
                message: e.message.clone(),
                retryable: e.retryable,
                details: e.details.clone(),
            }),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "ok": self.error.is_none(),
            "command": self.command,
            "sessionId": self.session_id,
            "data": self.data,
            "error": self.error,
        })
    }

    /// Extract a session id from a daemon result payload when present.
    pub fn session_id_from(data: &Value) -> Option<String> {
        data.get("session_id")
            .or_else(|| data.get("sessionId"))
            .and_then(|v| v.as_str())
            .map(String::from)
    }
}

/// Render an envelope in the requested format. Returns the process exit
/// code (§10.2).
pub fn render(envelope: &Envelope, format: &str, quiet: bool) -> i32 {
    match format {
        "json" => {
            println!(
                "{}",
                serde_json::to_string(&envelope.to_json()).unwrap_or_default()
            );
        }
        _ => {
            if quiet {
                // Text+quiet: print only the data payload compactly.
            }
            match &envelope.error {
                Some(e) => {
                    eprintln!("error [{}]: {}", e.code, e.message);
                    if let Some(data) = &envelope.data {
                        println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
                    }
                }
                None => {
                    if let Some(data) = &envelope.data {
                        println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
                    } else {
                        println!("ok");
                    }
                }
            }
        }
    }
    match &envelope.error {
        Some(e) => exit_code_for(&e.code),
        None => 0,
    }
}

fn exit_code_for(code: &str) -> i32 {
    // Mirror ErrorCode::exit_code without a parse round-trip.
    match code {
        "INVALID_ARGUMENT" => 2,
        "CONFIG_INVALID" => 3,
        "CONNECTION_REFUSED" | "CONNECTION_TIMEOUT" | "WEBSOCKET_HANDSHAKE_FAILED" => 4,
        "TRANSPORT_PROTOCOL_ERROR" | "DAP_PROTOCOL_ERROR" => 5,
        "DAP_REQUEST_TIMEOUT" => 8,
        "SESSION_NOT_FOUND" => 6,
        "SESSION_NOT_READY"
        | "SESSION_NOT_STOPPED"
        | "SESSION_TERMINATED"
        | "STALE_STOP"
        | "VARIABLE_REFERENCE_STALE"
        | "FRAME_NOT_FOUND"
        | "THREAD_NOT_FOUND"
        | "BREAKPOINT_UNVERIFIED"
        | "EVALUATION_FAILED" => 7,
        "CAPABILITY_UNSUPPORTED" => 9,
        "DEBUGGER_OWNERSHIP_CONFLICT" | "DEBUGGER_ALREADY_ATTACHED" => 10,
        "PROCESS_START_FAILED" => 11,
        "PROCESS_EXITED" => 12,
        _ => 1,
    }
}

pub fn invalid_arg(msg: impl Into<String>) -> BridgeError {
    BridgeError::new(ErrorCode::InvalidArgument, msg)
}
