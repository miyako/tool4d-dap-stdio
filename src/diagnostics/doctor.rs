use std::time::Duration;

use serde::Serialize;
use serde_json::json;

use crate::config::Config;
use crate::core::errors::Result;
use crate::daemon::ipc;
use crate::process::discovery;

/// Structured `doctor` report (§9A).
#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub schema_version: u32,
    pub platform: String,
    pub executable_candidates: Vec<discovery::DiscoveredExecutable>,
    pub selected_executable: Option<SelectedExecutable>,
    pub daemon: DaemonStatus,
    pub endpoint: EndpointStatus,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct SelectedExecutable {
    pub path: String,
    pub exists: bool,
    pub version_output: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonStatus {
    Running { instance_id: String, pid: u32 },
    NotRunning,
    StaleRecord,
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct EndpointStatus {
    pub transport: String,
    pub target: String,
    pub tcp_reachable: Option<bool>,
    pub note: String,
}

/// Run diagnostics and return the structured report. Never fails hard;
/// problems are reported as fields/warnings.
pub async fn run_doctor(config: &Config, executable: Option<&str>) -> Result<DoctorReport> {
    let mut warnings = Vec::new();

    // Executable discovery.
    let mut candidates = discovery::candidate_paths()
        .into_iter()
        .map(|p| discovery::DiscoveredExecutable {
            path: p.clone(),
            source: "conventional-path".to_string(),
            product_hint: guess_product(&p),
        })
        .collect::<Vec<_>>();
    candidates.extend(discovery::which_candidates().await);
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates.dedup_by(|a, b| a.path == b.path);

    let selected_executable = executable.map(|path| {
        let exists = std::path::Path::new(path).exists();
        if !exists {
            warnings.push(format!("selected executable '{path}' does not exist"));
        }
        SelectedExecutable {
            path: path.to_string(),
            exists,
            version_output: None,
        }
    });
    if executable.is_none() && !candidates.is_empty() {
        warnings.push(format!(
            "{} executable candidate(s) found; none selected — pass --executable or configure one",
            candidates.len()
        ));
    }

    // Daemon status.
    let daemon = match ipc::read_identity().await {
        Ok(Some(id)) => DaemonStatus::Running {
            instance_id: id.instance_id,
            pid: id.pid,
        },
        Ok(None) => DaemonStatus::NotRunning,
        Err(_) => DaemonStatus::Unknown,
    };

    // Endpoint reachability: TCP connect only proves a listener exists, not
    // that it speaks DAP (§9A).
    let host = &config.connection.host;
    let port = config.connection.port.or(config.connection.server_port);
    let (target, tcp_reachable, note) = match (config.connection.transport.as_str(), port) {
        ("stdio", _) => (
            "stdio (child process pipes)".to_string(),
            None,
            "stdio transport has no network endpoint".to_string(),
        ),
        (_, Some(p)) => {
            let addr = format!("{host}:{p}");
            let reachable = tokio::time::timeout(
                Duration::from_millis(1500),
                tokio::net::TcpStream::connect(&addr),
            )
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false);
            (
                addr.clone(),
                Some(reachable),
                if reachable {
                    "TCP connect succeeded; DAP handshake not attempted".to_string()
                } else {
                    "no listener reachable at endpoint".to_string()
                }
                .to_string(),
            )
        }
        (_, None) => (
            format!("{host}:<unconfigured>"),
            None,
            "no debugger port configured".to_string(),
        ),
    };
    if tcp_reachable == Some(false) {
        warnings.push("configured endpoint is not reachable".to_string());
    }

    Ok(DoctorReport {
        schema_version: 1,
        platform: std::env::consts::OS.to_string(),
        executable_candidates: candidates,
        selected_executable,
        daemon,
        endpoint: EndpointStatus {
            transport: config.connection.transport.clone(),
            target,
            tcp_reachable,
            note,
        },
        warnings,
    })
}

fn guess_product(path: &std::path::Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if name.contains("tool4d") {
        "tool4d".into()
    } else if name.contains("Server") {
        "4d-server".into()
    } else {
        "4d".into()
    }
}

/// Text rendering for humans; JSON rendering uses Serialize directly.
pub fn render_text(report: &DoctorReport) -> String {
    let mut out = String::new();
    out.push_str(&format!("platform: {}\n", report.platform));
    out.push_str(&format!(
        "executables: {} candidate(s)\n",
        report.executable_candidates.len()
    ));
    for c in &report.executable_candidates {
        out.push_str(&format!(
            "  - {} ({}, {})\n",
            c.path.display(),
            c.source,
            c.product_hint
        ));
    }
    if let Some(sel) = &report.selected_executable {
        out.push_str(&format!(
            "selected: {} ({})\n",
            sel.path,
            if sel.exists { "exists" } else { "MISSING" }
        ));
    }
    match &report.daemon {
        DaemonStatus::Running { instance_id, pid } => {
            out.push_str(&format!("daemon: running (pid {pid}, {instance_id})\n"));
        }
        DaemonStatus::NotRunning => out.push_str("daemon: not running\n"),
        DaemonStatus::StaleRecord => out.push_str("daemon: stale identity record\n"),
        DaemonStatus::Unknown => out.push_str("daemon: status unknown\n"),
    }
    out.push_str(&format!(
        "endpoint: {} @ {} (tcp_reachable={:?})\n",
        report.endpoint.transport, report.endpoint.target, report.endpoint.tcp_reachable
    ));
    out.push_str(&format!("note: {}\n", report.endpoint.note));
    for w in &report.warnings {
        out.push_str(&format!("warning: {w}\n"));
    }
    let _ = json!(report); // keep serde_json import meaningful for callers
    out
}
