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
/// reference extension: the attribute `publication_port="N"` in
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
        if let Some(n) =
            xml_attribute(&text, "publication_port").and_then(|v| v.parse::<u16>().ok())
        {
            return n.checked_add(2);
        }
    }
    None
}

/// Value of the first XML attribute called `name`, wherever it stands: 4D
/// may write several attributes on one line (issue #12). Comments are
/// skipped so a commented-out setting is not used.
fn xml_attribute<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text;
    while !rest.is_empty() {
        let (part, next) = match rest.split_once("<!--") {
            Some((part, tail)) => (part, tail.split_once("-->").map_or("", |(_, t)| t)),
            None => (rest, ""),
        };
        for (at, _) in part.match_indices(name) {
            // A longer name such as `old_publication_port` must not match.
            if !part[..at].ends_with(|c: char| c.is_whitespace()) && at > 0 {
                continue;
            }
            let Some(value) = part[at + name.len()..].trim_start().strip_prefix('=') else {
                continue;
            };
            let value = value.trim_start();
            if let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\''))
                && let Some((value, _)) = value[1..].split_once(quote)
            {
                return Some(value.trim());
            }
        }
        rest = next;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn port(settings: &str) -> Option<u16> {
        let dir = tempfile::tempdir().unwrap();
        let sources = dir.path().join("Project/Sources");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::write(sources.join("settings.4DSettings"), settings).unwrap();
        let project = dir.path().join("Project/App.4DProject");
        debugger_port_from_project(project.to_str().unwrap())
    }

    #[test]
    fn port_is_found_wherever_the_attribute_stands() {
        for settings in [
            "<net\n  publication_port=\"20000\"\n/>",
            "<net allow_ssl=\"true\" publication_port=\"20000\" x=\"1\"/>",
            "<net allow_ssl=\"true\"\tpublication_port = '20000'/>",
            "<!-- <net publication_port=\"1\"/> --><net publication_port=\"20000\"/>",
        ] {
            assert_eq!(port(settings), Some(20002), "{settings}");
        }
    }

    #[test]
    fn no_port_without_a_usable_attribute() {
        for settings in [
            "",
            "<net/>",
            "<net old_publication_port=\"20000\"/>",
            "<net publication_port_v6=\"20000\"/>",
            "<net publication_port=\"\"/>",
            "<net publication_port=\"65535\"/>",
            "<!-- <net publication_port=\"20000\"/>",
        ] {
            assert_eq!(port(settings), None, "{settings}");
        }
    }
}
