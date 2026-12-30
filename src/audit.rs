use std::path::PathBuf;

use serde::Serialize;

/// Append-only JSONL audit trail (DESIGN.md §15.6).
///
/// Records operation type, timestamp, session ID, outcome, and caller
/// identity. It deliberately never records request parameters — evaluated
/// expressions and variable values stay out of the log.
#[derive(Debug, Clone)]
pub struct AuditLog {
    path: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct AuditEntry<'a> {
    ts: String,
    caller: &'a str,
    method: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<&'a str>,
    outcome: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'a str>,
}

impl AuditLog {
    /// `enabled=false` or an unwritable path disables recording.
    pub fn new(enabled: bool, path: Option<PathBuf>) -> Self {
        Self {
            path: if enabled { path } else { None },
        }
    }

    /// Default location: `<state dir>/audit.jsonl`.
    pub fn default_path() -> PathBuf {
        crate::daemon::ipc::state_dir().join("audit.jsonl")
    }

    /// Record one operation. Best-effort: audit failures never fail the
    /// operation itself, but are logged at warn level.
    pub fn record(
        &self,
        caller: &str,
        method: &str,
        session_id: Option<&str>,
        outcome: &str,
        error_code: Option<&str>,
    ) {
        let Some(path) = &self.path else { return };
        let entry = AuditEntry {
            ts: chrono::Utc::now().to_rfc3339(),
            caller,
            method,
            session_id,
            outcome,
            error_code,
        };
        let Ok(line) = serde_json::to_string(&entry) else {
            return;
        };
        use std::io::Write;
        let result = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = result {
            tracing::warn!("audit write failed: {e}");
        }
    }
}
