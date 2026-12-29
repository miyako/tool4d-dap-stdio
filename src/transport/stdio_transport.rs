use std::collections::VecDeque;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

use super::envelope::EnvelopeMode;
use super::{FramedTransport, Transport};
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// Bound on retained stderr lines for diagnostics (§17.5).
pub const STDERR_TAIL_LINES: usize = 200;

/// Specification for a child process whose stdio carries DAP messages.
#[derive(Debug, Clone)]
pub struct StdioSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
}

/// Bounded tail of a process output stream.
#[derive(Debug, Default)]
pub struct OutputTail {
    lines: VecDeque<String>,
    truncated: bool,
    total_lines: u64,
}

impl OutputTail {
    pub fn push(&mut self, line: String) {
        self.total_lines += 1;
        if self.lines.len() >= STDERR_TAIL_LINES {
            self.lines.pop_front();
            self.truncated = true;
        }
        self.lines.push_back(line);
    }

    pub fn snapshot(&self) -> (Vec<String>, bool, u64) {
        (
            self.lines.iter().cloned().collect(),
            self.truncated,
            self.total_lines,
        )
    }
}

pub type SharedOutputTail = Arc<Mutex<OutputTail>>;

pub fn spawn_output_drain<R>(stream: R, tail: SharedOutputTail)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            tail.lock().await.push(line);
        }
    });
}

/// Transport speaking newline-delimited DAP over a child process's
/// stdin/stdout. stderr is drained continuously into a bounded tail so the
/// child cannot block on a full pipe.
pub struct StdioTransport {
    inner: FramedTransport<tokio::process::ChildStdout, tokio::process::ChildStdin>,
    pub stderr_tail: SharedOutputTail,
}

impl StdioTransport {
    /// Spawn `spec` and return the transport plus the child handle. The
    /// caller owns process supervision (waiting for exit).
    pub async fn spawn(
        spec: &StdioSpec,
        mode: EnvelopeMode,
    ) -> Result<(Self, tokio::process::Child)> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .stdin(std::process::Stdio::piped())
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
                format!("failed to spawn '{}': {e}", spec.program),
            )
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            BridgeError::new(ErrorCode::ProcessStartFailed, "child stdin unavailable")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            BridgeError::new(ErrorCode::ProcessStartFailed, "child stdout unavailable")
        })?;
        let stderr_tail: SharedOutputTail = Arc::new(Mutex::new(OutputTail::default()));
        if let Some(stderr) = child.stderr.take() {
            spawn_output_drain(stderr, stderr_tail.clone());
        }
        Ok((
            Self {
                inner: FramedTransport::new(stdout, stdin, mode),
                stderr_tail,
            },
            child,
        ))
    }
}

impl Transport for StdioTransport {
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        self.inner.send(message)
    }

    fn recv(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_ {
        self.inner.recv()
    }

    fn close(&mut self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        self.inner.close()
    }
}
