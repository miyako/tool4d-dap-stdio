use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::transport::stdio_transport::{SharedOutputTail, spawn_output_drain};

/// Specification for launching a 4D executable (§5.3). Arguments are passed
/// as an array — never shell-concatenated.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub executable: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
    /// Add `--dap` automatically unless the caller already supplied it.
    pub dap_flag: bool,
}

/// Convert CLI launch options into a stdio-DAP process spec.
pub fn launch_stdio_session_spec(spec: LaunchSpec) -> crate::transport::StdioSpec {
    crate::transport::StdioSpec {
        program: spec.executable,
        args: spec.args,
        env: spec.env,
        cwd: spec.cwd,
    }
}

/// A spawned target process with captured output.
pub struct SpawnedProcess {
    pub child: Child,
    /// Live stdout lines for readiness scanning (also mirrored to tail).
    pub stdout_lines: mpsc::Receiver<String>,
    pub stderr_tail: SharedOutputTail,
    pub stdout_tail: SharedOutputTail,
}

/// Spawn a process whose stdout is NOT the DAP channel (e.g. WebSocket
/// launch, where stdout is scanned for a readiness marker or endpoint URL).
pub async fn spawn_captured(spec: &LaunchSpec) -> Result<SpawnedProcess> {
    let mut args = spec.args.clone();
    if spec.dap_flag && !args.iter().any(|a| a == "--dap") {
        args.push("--dap".to_string());
    }
    let mut cmd = Command::new(&spec.executable);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| {
        BridgeError::new(
            ErrorCode::ProcessStartFailed,
            format!("failed to spawn '{}': {e}", spec.executable),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        BridgeError::new(ErrorCode::ProcessStartFailed, "child stdout unavailable")
    })?;
    let stderr_tail: SharedOutputTail = Default::default();
    if let Some(stderr) = child.stderr.take() {
        spawn_output_drain(stderr, stderr_tail.clone());
    }
    let stdout_tail: SharedOutputTail = Default::default();
    let (tx, rx) = mpsc::channel::<String>(256);
    {
        let tail = stdout_tail.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tail.lock().await.push(line.clone());
                if tx.send(line).await.is_err() {
                    break;
                }
            }
        });
    }
    Ok(SpawnedProcess {
        child,
        stdout_lines: rx,
        stderr_tail,
        stdout_tail,
    })
}

/// Wait for a child to exit or `timeout`, returning exit diagnostics
/// (§5.5). Does not kill the process.
pub async fn wait_exit_or_timeout(
    child: &mut Child,
    timeout: Duration,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(status) => Ok(Some(status?)),
        Err(_) => Ok(None),
    }
}
