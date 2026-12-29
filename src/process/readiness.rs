use std::time::Duration;

use tokio::sync::mpsc;

use crate::core::errors::{BridgeError, ErrorCode, Result};

/// Endpoint discovered from a launched process's stdout.
#[derive(Debug, Clone)]
pub enum WsEndpoint {
    /// A `ws://`/`wss://` URL observed verbatim.
    Url(String),
    /// A port number; the caller applies its URL template.
    Port(u16),
}

/// Scan process stdout for a debugger endpoint.
///
/// Candidate signals (unverified — Phase 0 must confirm which, if any, a
/// given 4D build emits):
/// - `DAP_READY` marker (possibly followed by host/port details)
/// - an explicit `ws://` or `wss://` URL
/// - `listening on port N` style messages
pub async fn wait_for_ws_endpoint(
    mut lines: mpsc::Receiver<String>,
    timeout: Duration,
) -> Result<WsEndpoint> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return Err(BridgeError::new(
                ErrorCode::ConnectionTimeout,
                format!("timed out after {}s waiting for DAP endpoint", timeout.as_secs()),
            ));
        }
        match tokio::time::timeout(deadline - now, lines.recv()).await {
            Ok(Some(line)) => {
                if let Some(ep) = parse_endpoint_line(&line) {
                    return Ok(ep);
                }
            }
            Ok(None) => {
                return Err(BridgeError::new(
                    ErrorCode::ProcessExited,
                    "process stdout closed before a DAP endpoint was announced",
                ));
            }
            Err(_) => {
                return Err(BridgeError::new(
                    ErrorCode::ConnectionTimeout,
                    format!("timed out after {}s waiting for DAP endpoint", timeout.as_secs()),
                ));
            }
        }
    }
}

fn parse_endpoint_line(line: &str) -> Option<WsEndpoint> {
    // Explicit WebSocket URL wins.
    for scheme in ["wss://", "ws://"] {
        if let Some(idx) = line.find(scheme) {
            let rest = &line[idx..];
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                .unwrap_or(rest.len());
            let url = &rest[..end];
            if url.len() > scheme.len() {
                return Some(WsEndpoint::Url(url.to_string()));
            }
        }
    }
    // "port 19815" / "port=19815" near a DAP/ready marker.
    let lower = line.to_lowercase();
    if lower.contains("dap_ready") || lower.contains("debugger") || lower.contains("listening") {
        for token in lower.split(|c: char| !(c.is_ascii_digit())) {
            if token.len() >= 4 && token.len() <= 5 {
                if let Ok(port) = token.parse::<u16>() {
                    if (1..=65535).contains(&port) {
                        return Some(WsEndpoint::Port(port));
                    }
                }
            }
        }
    }
    None
}
