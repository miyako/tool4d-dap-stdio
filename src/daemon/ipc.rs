use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::core::errors::{BridgeError, ErrorCode, Result};

/// IPC protocol version (DESIGN.md §13A.1).
pub const IPC_PROTOCOL_VERSION: u32 = 1;

/// Where the daemon listens.
#[derive(Debug, Clone)]
pub enum IpcEndpoint {
    #[cfg(unix)]
    Unix(PathBuf),
    /// Fallback for platforms without Unix sockets: loopback TCP. The port
    /// is recorded in the daemon identity file.
    Tcp { addr: String, port: u16 },
}

impl IpcEndpoint {
    /// Client-side connect target description.
    pub fn describe(&self) -> String {
        match self {
            #[cfg(unix)]
            IpcEndpoint::Unix(p) => p.display().to_string(),
            IpcEndpoint::Tcp { addr, port } => format!("{addr}:{port}"),
        }
    }
}

/// A daemon identity record stored next to the socket (§8.7).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonIdentity {
    pub protocol_version: u32,
    pub pid: u32,
    pub instance_id: String,
    pub started_at: String,
    pub endpoint: String,
    /// Per-daemon capability token; file permissions restrict access.
    pub token: String,
}

/// NDJSON request envelope (§13A.2).
#[derive(Debug, Serialize, Deserialize)]
pub struct IpcRequest {
    pub protocol_version: u32,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Caller identity for audit (`cli`, `mcp`, `proxy`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    /// Client-requested permission profile; the daemon intersects it with
    /// its own policy and never elevates (§15.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// NDJSON response envelope (§13A.3).
#[derive(Debug, Serialize, Deserialize)]
pub struct IpcResponse {
    pub protocol_version: u32,
    pub request_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<IpcError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl From<&BridgeError> for IpcError {
    fn from(e: &BridgeError) -> Self {
        Self {
            code: e.code.as_str().to_string(),
            message: e.message.clone(),
            retryable: e.retryable,
            details: e.details.clone(),
        }
    }
}

/// Send one request and await its response over a fresh connection.
pub async fn call(endpoint: &IpcEndpoint, token: &str, request: IpcRequest) -> Result<IpcResponse> {
    match endpoint {
        #[cfg(unix)]
        IpcEndpoint::Unix(path) => {
            let stream = tokio::net::UnixStream::connect(path).await.map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::ConnectionRefused
                {
                    BridgeError::new(
                        ErrorCode::DaemonUnavailable,
                        format!("daemon not reachable at {}: {e}", path.display()),
                    )
                } else {
                    map_io(&e)
                }
            })?;
            roundtrip(stream, token, request).await
        }
        IpcEndpoint::Tcp { addr, port } => {
            let stream = tokio::net::TcpStream::connect(format!("{addr}:{port}"))
                .await
                .map_err(|e| map_io(&e))?;
            roundtrip(stream, token, request).await
        }
    }
}

async fn roundtrip<S>(stream: S, token: &str, mut request: IpcRequest) -> Result<IpcResponse>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    request.token = Some(token.to_string());
    let text = serde_json::to_string(&request)
        .map_err(|e| BridgeError::new(ErrorCode::DaemonProtocolError, e.to_string()))?;
    write
        .write_all(text.as_bytes())
        .await
        .map_err(|e| map_io(&e))?;
    write.write_all(b"\n").await.map_err(|e| map_io(&e))?;
    write.flush().await.map_err(|e| map_io(&e))?;

    let mut line = String::new();
    let n = reader.read_line(&mut line).await.map_err(|e| map_io(&e))?;
    if n == 0 {
        return Err(BridgeError::new(
            ErrorCode::DaemonUnavailable,
            "daemon closed the connection without a response",
        ));
    }
    serde_json::from_str(line.trim()).map_err(|e| {
        BridgeError::new(
            ErrorCode::DaemonProtocolError,
            format!("invalid daemon response: {e}"),
        )
    })
}

pub fn map_io(e: &std::io::Error) -> BridgeError {
    match e.kind() {
        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => {
            BridgeError::new(ErrorCode::DaemonUnavailable, e.to_string())
        }
        _ => BridgeError::new(ErrorCode::DaemonProtocolError, e.to_string()),
    }
}

/// Resolve the daemon's config/state directory. `FOURD_DEBUGGER_STATE_DIR`
/// overrides everything (used by tests and packaging).
pub fn state_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("FOURD_DEBUGGER_STATE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("4d-debugger");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
            return PathBuf::from(dir).join("4d-debugger");
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("4d-debugger");
        }
        return PathBuf::from("/tmp/4d-debugger");
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("4d-debugger");
        }
        return std::env::temp_dir().join("4d-debugger");
    }
    #[allow(unreachable_code)]
    PathBuf::from("/tmp/4d-debugger")
}

/// Identity file path inside the state dir.
pub fn identity_path() -> PathBuf {
    state_dir().join("daemon.json")
}

#[cfg(unix)]
pub fn socket_path() -> PathBuf {
    state_dir().join("daemon.sock")
}

/// Read the identity file, validating the recorded PID is alive (§8.7).
pub async fn read_identity() -> Result<Option<DaemonIdentity>> {
    let path = identity_path();
    let text = match tokio::fs::read_to_string(&path).await {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(map_io(&e)),
    };
    let identity: DaemonIdentity = serde_json::from_str(&text).map_err(|e| {
        BridgeError::new(
            ErrorCode::DaemonProtocolError,
            format!("corrupt daemon identity file: {e}"),
        )
    })?;
    if identity.protocol_version != IPC_PROTOCOL_VERSION {
        return Err(BridgeError::new(
            ErrorCode::DaemonProtocolError,
            format!(
                "daemon protocol version {} unsupported (expected {IPC_PROTOCOL_VERSION})",
                identity.protocol_version
            ),
        ));
    }
    if !pid_alive(identity.pid) {
        // Stale record: remove it so a new daemon can start cleanly.
        let _ = tokio::fs::remove_file(&path).await;
        return Ok(None);
    }
    Ok(Some(identity))
}

#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    // kill(pid, 0) checks existence without signaling.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE
    }
}

/// Client-side handle to a running daemon.
#[derive(Debug, Clone)]
pub struct DaemonClient {
    pub endpoint: IpcEndpoint,
    pub token: String,
    pub instance_id: String,
    /// Caller identity recorded in the daemon audit trail.
    pub caller: String,
    /// Optional client-requested permission profile (§15.3).
    pub profile: Option<String>,
}

impl DaemonClient {
    /// Connect to the recorded daemon, or start one on demand (§3.7).
    pub async fn connect_or_start() -> Result<Self> {
        Self::connect_or_start_as("cli").await
    }

    /// Connect or start with an explicit caller identity.
    pub async fn connect_or_start_as(caller: &'static str) -> Result<Self> {
        if let Some(mut client) = Self::connect_existing().await? {
            client.caller = caller.to_string();
            return Ok(client);
        }
        Self::connect_or_start_inner(caller).await
    }

    /// Set a client-requested permission profile for subsequent calls.
    pub fn with_profile(mut self, profile: Option<String>) -> Self {
        self.profile = profile;
        self
    }

    async fn connect_or_start_inner(caller: &'static str) -> Result<Self> {
        if let Some(mut client) = Self::connect_existing().await? {
            client.caller = caller.to_string();
            return Ok(client);
        }
        start_daemon().await?;
        // Wait for the identity file to appear and the daemon to answer.
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if let Some(mut client) = Self::connect_existing().await? {
                client.caller = caller.to_string();
                // Verify with a ping before declaring success.
                let req = IpcRequest {
                    protocol_version: IPC_PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    token: None,
                    caller: Some(client.caller.clone()),
                    profile: None,
                    method: "ping".to_string(),
                    params: Value::Null,
                };
                if call(&client.endpoint, &client.token, req).await.is_ok() {
                    return Ok(client);
                }
            }
        }
        Err(BridgeError::new(
            ErrorCode::DaemonUnavailable,
            "daemon did not become ready after auto-start",
        ))
    }

    /// Connect only if a live daemon is recorded; `Ok(None)` otherwise.
    pub async fn connect_existing() -> Result<Option<Self>> {
        let Some(identity) = read_identity().await? else {
            return Ok(None);
        };
        let endpoint = endpoint_from_identity(&identity);
        Ok(Some(Self {
            endpoint,
            token: identity.token,
            instance_id: identity.instance_id,
            caller: "cli".to_string(),
            profile: None,
        }))
    }

    /// One RPC call; returns `result` or the daemon's structured error.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let request = IpcRequest {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id: new_request_id(),
            token: None,
            caller: Some(self.caller.clone()),
            profile: self.profile.clone(),
            method: method.to_string(),
            params,
        };
        let response = call(&self.endpoint, &self.token, request).await?;
        if response.ok {
            Ok(response.result.unwrap_or(Value::Null))
        } else {
            let e = response.error.unwrap_or(IpcError {
                code: ErrorCode::Internal.as_str().to_string(),
                message: "unknown daemon error".to_string(),
                retryable: None,
                details: None,
            });
            let code = parse_error_code(&e.code);
            Err(BridgeError {
                code,
                message: e.message,
                retryable: e.retryable,
                details: e.details,
            })
        }
    }

    /// Request daemon shutdown (used by `daemon stop`).
    pub async fn shutdown(&self) -> Result<()> {
        let _ = self.call("daemon.shutdown", Value::Null).await;
        Ok(())
    }
}

fn endpoint_from_identity(identity: &DaemonIdentity) -> IpcEndpoint {
    #[cfg(unix)]
    {
        let _ = identity;
        IpcEndpoint::Unix(socket_path())
    }
    #[cfg(not(unix))]
    {
        // identity.endpoint is "addr:port" for the TCP fallback.
        let mut parts = identity.endpoint.rsplitn(2, ':');
        let port = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let addr = parts.next().unwrap_or("127.0.0.1").to_string();
        IpcEndpoint::Tcp { addr, port }
    }
}

fn parse_error_code(code: &str) -> ErrorCode {
    use ErrorCode::*;
    match code {
        "INVALID_ARGUMENT" => InvalidArgument,
        "CONFIG_INVALID" => ConfigInvalid,
        "CONNECTION_REFUSED" => ConnectionRefused,
        "CONNECTION_TIMEOUT" => ConnectionTimeout,
        "WEBSOCKET_HANDSHAKE_FAILED" => WebsocketHandshakeFailed,
        "TRANSPORT_PROTOCOL_ERROR" => TransportProtocolError,
        "DAP_PROTOCOL_ERROR" => DapProtocolError,
        "DAP_REQUEST_TIMEOUT" => DapRequestTimeout,
        "DEBUGGER_NOT_AVAILABLE" => DebuggerNotAvailable,
        "DEBUGGER_ALREADY_ATTACHED" => DebuggerAlreadyAttached,
        "DEBUGGER_OWNERSHIP_CONFLICT" => DebuggerOwnershipConflict,
        "SESSION_NOT_FOUND" => SessionNotFound,
        "SESSION_NOT_READY" => SessionNotReady,
        "SESSION_TERMINATED" => SessionTerminated,
        "SESSION_NOT_STOPPED" => SessionNotStopped,
        "PROCESS_START_FAILED" => ProcessStartFailed,
        "PROCESS_EXITED" => ProcessExited,
        "BREAKPOINT_UNVERIFIED" => BreakpointUnverified,
        "THREAD_NOT_FOUND" => ThreadNotFound,
        "FRAME_NOT_FOUND" => FrameNotFound,
        "VARIABLE_REFERENCE_STALE" => VariableReferenceStale,
        "EVALUATION_FAILED" => EvaluationFailed,
        "CAPABILITY_UNSUPPORTED" => CapabilityUnsupported,
        "PERMISSION_DENIED" => PermissionDenied,
        "OPERATION_CANCELLED" => OperationCancelled,
        "STALE_STOP" => StaleStop,
        "EVENT_HISTORY_GAP" => EventHistoryGap,
        "DAEMON_UNAVAILABLE" => DaemonUnavailable,
        "DAEMON_PROTOCOL_ERROR" => DaemonProtocolError,
        _ => Internal,
    }
}

fn new_request_id() -> String {
    format!("req_{:016x}", rand_u64())
}

fn rand_u64() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = nanos ^ (std::process::id() as u64) << 32;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x
}

/// Spawn `4d-debugger serve` detached and return immediately.
/// `FOURD_DEBUGGER_DAEMON_EXE` overrides the executable (tests/packaging).
async fn start_daemon() -> Result<()> {
    let exe = std::env::var("FOURD_DEBUGGER_DAEMON_EXE")
        .map(PathBuf::from)
        .or_else(|_| std::env::current_exe().map_err(|e| map_io(&e)))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    keep_std_handles_private();
    cmd.spawn().map_err(|e| map_io(&e))?;
    Ok(())
}

/// Windows hands every inheritable handle to a child, even when the child's
/// own stdio is redirected. The daemon would then hold the caller's output
/// pipe open, and a script capturing this command's output would wait until
/// the daemon exits.
#[cfg(windows)]
fn keep_std_handles_private() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: plain calls on this process's own standard handles. A
        // missing handle only makes the second call fail, which is harmless.
        unsafe { SetHandleInformation(GetStdHandle(id), HANDLE_FLAG_INHERIT, 0) };
    }
}
