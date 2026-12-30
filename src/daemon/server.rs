use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::ipc::{
    self, DaemonIdentity, IPC_PROTOCOL_VERSION, IpcEndpoint, IpcError, IpcRequest, IpcResponse,
};
use super::rpc;
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::core::manager::SessionManager;

/// Shared daemon state.
pub struct DaemonState {
    pub manager: SessionManager,
    pub instance_id: String,
    pub token: String,
    pub shutdown_requested: AtomicBool,
    /// Server-side permission ceiling (§15.3).
    pub profile: crate::security::PermissionProfile,
    /// Append-only audit trail (§15.6).
    pub audit: crate::audit::AuditLog,
    /// Security policy flags mirrored from config (§15.4).
    pub allow_evaluate: bool,
    pub allow_process_launch: bool,
    /// Remote↔local source path mappings (§16.2).
    pub source_map: crate::source_map::SourceMap,
}

pub struct DaemonInfo {
    pub instance_id: String,
    pub pid: u32,
    pub endpoint: String,
}

#[allow(dead_code)] // Tcp variant is used on non-unix platforms
enum Listener {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    Tcp(tokio::net::TcpListener),
}

impl Listener {
    async fn accept(&self) -> std::io::Result<ListenerStream> {
        match self {
            #[cfg(unix)]
            Listener::Unix(l) => {
                let (s, _) = l.accept().await?;
                Ok(ListenerStream::Unix(s))
            }
            Listener::Tcp(l) => {
                let (s, _) = l.accept().await?;
                Ok(ListenerStream::Tcp(s))
            }
        }
    }
}

enum ListenerStream {
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    Tcp(tokio::net::TcpStream),
}

/// Run the daemon foreground loop until shutdown.
pub async fn serve(config: crate::config::Config) -> Result<()> {
    let state_dir = ipc::state_dir();
    tokio::fs::create_dir_all(&state_dir)
        .await
        .map_err(|e| ipc::map_io(&e))?;

    let token = random_token();
    let instance_id = format!("daemon_{:016x}", rand_u64());

    let (listener, endpoint) = bind(&state_dir).await?;

    let identity = DaemonIdentity {
        protocol_version: IPC_PROTOCOL_VERSION,
        pid: std::process::id(),
        instance_id: instance_id.clone(),
        started_at: chrono::Utc::now().to_rfc3339(),
        endpoint: endpoint.describe(),
        token: token.clone(),
    };
    let id_path = ipc::identity_path();
    let id_text = serde_json::to_string_pretty(&identity)
        .map_err(|e| BridgeError::new(ErrorCode::Internal, e.to_string()))?;
    tokio::fs::write(&id_path, id_text)
        .await
        .map_err(|e| ipc::map_io(&e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&id_path, std::fs::Permissions::from_mode(0o600));
    }

    let profile = crate::security::PermissionProfile::parse(&config.permissions.profile)?;
    let audit_path = config
        .audit
        .path
        .as_ref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::audit::AuditLog::default_path);
    let state = Arc::new(DaemonState {
        manager: SessionManager::new(),
        instance_id: instance_id.clone(),
        token,
        shutdown_requested: AtomicBool::new(false),
        profile,
        audit: crate::audit::AuditLog::new(config.audit.enabled, Some(audit_path)),
        allow_evaluate: config.security.allow_evaluate,
        allow_process_launch: config.security.allow_process_launch,
        source_map: crate::source_map::SourceMap::new(&config.source_mappings),
    });

    // Optional HTTP/SSE service (§14). Loopback-only unless remote hosts
    // are explicitly allowed.
    if let Some(addr) = &config.service.http_bind {
        let host = addr.rsplit_once(':').map(|(h, _)| h).unwrap_or("");
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let local = matches!(host, "127.0.0.1" | "localhost" | "::1");
        if !local && !config.security.allow_remote_hosts {
            return Err(BridgeError::new(
                ErrorCode::ConfigInvalid,
                format!(
                    "http bind '{addr}' is not loopback; set security.allow_remote_hosts to override"
                ),
            ));
        }
        let st = state.clone();
        let addr = addr.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::http::run_http(st, &addr).await {
                tracing::error!("http service stopped: {e}");
            }
        });
    }

    // SIGINT/SIGTERM also request shutdown.
    {
        let state = state.clone();
        tokio::spawn(async move {
            #[cfg(unix)]
            {
                let mut term =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = async { if let Some(t) = term.as_mut() { t.recv().await; } else { std::future::pending::<()>().await } } => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            state.shutdown_requested.store(true, Ordering::SeqCst);
        });
    }

    tracing::info!(instance_id = %instance_id, endpoint = %endpoint.describe(), "4d-debugger daemon listening");

    loop {
        if state.shutdown_requested.load(Ordering::SeqCst) {
            break;
        }
        let accepted =
            tokio::time::timeout(std::time::Duration::from_millis(250), listener.accept()).await;
        let stream = match accepted {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                tracing::warn!("accept failed: {e}");
                continue;
            }
            Err(_) => continue, // timeout: re-check shutdown flag
        };
        let state = state.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, &state).await {
                tracing::debug!("connection ended: {e}");
            }
        });
    }

    // Best-effort cleanup of owned sessions.
    for session in state.manager.list().await {
        session.shutdown().await;
    }
    #[cfg(unix)]
    let _ = tokio::fs::remove_file(&ipc::socket_path()).await;
    let _ = tokio::fs::remove_file(&id_path).await;
    Ok(())
}

async fn bind(state_dir: &std::path::Path) -> Result<(Listener, IpcEndpoint)> {
    #[cfg(unix)]
    {
        let path = ipc::socket_path();
        if path.exists() {
            let _ = tokio::fs::remove_file(&path).await;
        }
        let listener = tokio::net::UnixListener::bind(&path).map_err(|e| ipc::map_io(&e))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        let _ = state_dir;
        Ok((Listener::Unix(listener), IpcEndpoint::Unix(path)))
    }
    #[cfg(not(unix))]
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| ipc::map_io(&e))?;
        let port = listener.local_addr().map_err(|e| ipc::map_io(&e))?.port();
        let _ = state_dir;
        Ok((
            Listener::Tcp(listener),
            IpcEndpoint::Tcp {
                addr: "127.0.0.1".into(),
                port,
            },
        ))
    }
}

/// Handle one client connection: NDJSON request/response lines until EOF.
async fn handle_connection(stream: ListenerStream, state: &Arc<DaemonState>) -> Result<()> {
    let (read, mut write) = split_stream(stream);
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| ipc::map_io(&e))?;
        if n == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<IpcRequest>(trimmed) {
            Ok(request) => process_request(state, request).await,
            Err(e) => IpcResponse {
                protocol_version: IPC_PROTOCOL_VERSION,
                request_id: String::new(),
                ok: false,
                result: None,
                error: Some(IpcError {
                    code: ErrorCode::DaemonProtocolError.as_str().to_string(),
                    message: format!("invalid request JSON: {e}"),
                    retryable: None,
                    details: None,
                }),
            },
        };
        let text = serde_json::to_string(&response)
            .map_err(|e| BridgeError::new(ErrorCode::Internal, e.to_string()))?;
        write
            .write_all(text.as_bytes())
            .await
            .map_err(|e| ipc::map_io(&e))?;
        write.write_all(b"\n").await.map_err(|e| ipc::map_io(&e))?;
        write.flush().await.map_err(|e| ipc::map_io(&e))?;
    }
}

/// Unified stream type so Unix sockets and TCP fallback share one code path.
trait IoStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T> IoStream for T where T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
type BoxedStream = Box<dyn IoStream>;

fn split_stream(
    stream: ListenerStream,
) -> (
    tokio::io::ReadHalf<BoxedStream>,
    tokio::io::WriteHalf<BoxedStream>,
) {
    let boxed: BoxedStream = match stream {
        #[cfg(unix)]
        ListenerStream::Unix(s) => Box::new(s),
        ListenerStream::Tcp(s) => Box::new(s),
    };
    tokio::io::split(boxed)
}

async fn process_request(state: &Arc<DaemonState>, request: IpcRequest) -> IpcResponse {
    let request_id = request.request_id.clone();
    if request.protocol_version != IPC_PROTOCOL_VERSION {
        return IpcResponse {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            ok: false,
            result: None,
            error: Some(IpcError {
                code: ErrorCode::DaemonProtocolError.as_str().to_string(),
                message: format!(
                    "unsupported protocolVersion {} (expected {IPC_PROTOCOL_VERSION})",
                    request.protocol_version
                ),
                retryable: None,
                details: None,
            }),
        };
    }
    if request.token.as_deref() != Some(state.token.as_str()) {
        return IpcResponse {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            ok: false,
            result: None,
            error: Some(IpcError {
                code: ErrorCode::ConfigInvalid.as_str().to_string(),
                message: "invalid daemon token".to_string(),
                retryable: None,
                details: None,
            }),
        };
    }
    let caller = request
        .caller
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let session_id = request
        .params
        .get("sessionId")
        .and_then(|v| v.as_str())
        .map(String::from);
    let audit_denied = |state: &DaemonState, code: &str| {
        state.audit.record(
            &caller,
            &request.method,
            session_id.as_deref(),
            "denied",
            Some(code),
        );
    };

    // Permission profile enforcement (§15.3): effective profile is the
    // intersection of server policy and any client request.
    let required = crate::security::PermissionProfile::required_for(&request.method);
    let requested = match request.profile.as_deref() {
        Some(p) => match crate::security::PermissionProfile::parse(p) {
            Ok(profile) => Some(profile),
            Err(e) => {
                audit_denied(state, e.code.as_str());
                return permission_error(request_id, e);
            }
        },
        None => None,
    };
    let effective = crate::security::PermissionProfile::effective(state.profile, requested);
    if required > effective {
        audit_denied(state, ErrorCode::PermissionDenied.as_str());
        return permission_error(
            request_id,
            BridgeError::new(
                ErrorCode::PermissionDenied,
                format!(
                    "method '{}' requires '{}' profile; effective profile is '{}'",
                    request.method,
                    required.as_str(),
                    effective.as_str()
                ),
            ),
        );
    }

    let response = match rpc::dispatch(state, &request).await {
        Ok(result) => IpcResponse {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            ok: true,
            result: Some(result),
            error: None,
        },
        Err(e) => IpcResponse {
            protocol_version: IPC_PROTOCOL_VERSION,
            request_id,
            ok: false,
            result: None,
            error: Some(IpcError::from(&e)),
        },
    };
    // Audit: method, caller, session, outcome — never parameters (§15.6).
    state.audit.record(
        &caller,
        &request.method,
        session_id.as_deref(),
        if response.ok { "ok" } else { "error" },
        response.error.as_ref().map(|e| e.code.as_str()),
    );
    response
}

fn permission_error(request_id: String, e: BridgeError) -> IpcResponse {
    IpcResponse {
        protocol_version: IPC_PROTOCOL_VERSION,
        request_id,
        ok: false,
        result: None,
        error: Some(IpcError::from(&e)),
    }
}

fn random_token() -> String {
    format!("{:032x}", rand_u64() ^ rand_u64().rotate_left(17))
}

fn rand_u64() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    // Not cryptographic; sufficient as a local capability token combined
    // with 0600 file permissions.
    let mut x = nanos ^ (std::process::id() as u64) << 32;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x
}
