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
                format!(
                    "timed out after {}s waiting for DAP endpoint",
                    timeout.as_secs()
                ),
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
                    format!(
                        "timed out after {}s waiting for DAP endpoint",
                        timeout.as_secs()
                    ),
                ));
            }
        }
    }
}

/// Default 4D debugger (DAP) TCP port, confirmed against the
/// `4d-debugger` VS Code extension (Phase 0).
pub const DEFAULT_DEBUGGER_PORT: u16 = 19815;

/// Derive the debugger port from a 4D project's settings, mirroring the
/// reference extension: `publication_port = "N"` in
/// `Project/Sources/settings.4DSettings` maps to debugger port `N + 2`.
///
/// `project` is the `.4DProject` path; the settings file is searched at
/// `<project>/Project/Sources/settings.4DSettings` and, failing that, at
/// `<project-parent>/Project/Sources/settings.4DSettings` (the layout the
/// extension assumes relative to the workspace folder).
pub fn debugger_port_from_project(project: &str) -> Option<u16> {
    let project_path = std::path::Path::new(project);
    let mut candidates = Vec::new();
    if let Some(parent) = project_path.parent() {
        // Modern layout: `Project/X.4DProject` + `Project/Sources/`.
        candidates.push(parent.join("Sources/settings.4DSettings"));
        // Bundle layout and workspace-relative layout used by the
        // reference extension.
        candidates.push(parent.join("Project/Sources/settings.4DSettings"));
        if let Some(grandparent) = parent.parent() {
            candidates.push(grandparent.join("Project/Sources/settings.4DSettings"));
        }
    }
    candidates.push(project_path.join("Project/Sources/settings.4DSettings"));
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("publication_port")
                && let Some(value) = rest.trim_start().strip_prefix('=')
            {
                let digits: String = value
                    .trim()
                    .trim_matches('"')
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = digits.parse::<u16>() {
                    return n.checked_add(2);
                }
            }
        }
    }
    None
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
            if token.len() >= 4
                && token.len() <= 5
                && let Ok(port) = token.parse::<u16>()
                && (1..=65535).contains(&port)
            {
                return Some(WsEndpoint::Port(port));
            }
        }
    }
    None
}
