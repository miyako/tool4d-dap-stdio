use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::daemon::ipc::DaemonClient;

/// Maximum DAP message size accepted from proxy clients.
const MAX_DAP_MESSAGE: usize = 8 * 1024 * 1024;

/// Run the optional local DAP proxy (DESIGN.md §14A).
///
/// Listens on a loopback TCP endpoint, accepts DAP clients using standard
/// `Content-Length` framing, and forwards supported requests to the
/// daemon-owned session. Events are streamed back as DAP events.
pub async fn run_proxy(
    listen: &str,
    session_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
) -> Result<()> {
    let addr = parse_listen(listen)?;
    let listener = TcpListener::bind(&addr).await.map_err(|e| {
        BridgeError::new(
            ErrorCode::ConnectionRefused,
            format!("cannot bind {addr}: {e}"),
        )
    })?;
    tracing::info!(%addr, "4d-debugger DAP proxy listening");

    let client = DaemonClient::connect_or_start_as("proxy").await?;
    loop {
        let (stream, peer) = listener
            .accept()
            .await
            .map_err(|e| BridgeError::new(ErrorCode::Internal, format!("accept failed: {e}")))?;
        let client = client.clone();
        let sid = session_id.clone();
        let h = host.clone();
        let po = port;
        tokio::spawn(async move {
            if let Err(e) = handle_client(stream, client, sid, h, po).await {
                tracing::debug!("proxy client {peer} ended: {e}");
            }
        });
    }
}

fn parse_listen(listen: &str) -> Result<String> {
    if listen.contains(':') {
        let host = listen.rsplit_once(':').map(|(h, _)| h).unwrap_or("");
        let local = matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]");
        if !local {
            return Err(BridgeError::new(
                ErrorCode::ConfigInvalid,
                "DAP proxy binds loopback only; refusing non-local address",
            ));
        }
        Ok(listen.to_string())
    } else {
        Ok(format!("127.0.0.1:{listen}"))
    }
}

struct ProxyState {
    seq: AtomicU64,
    writer: Mutex<tokio::net::tcp::OwnedWriteHalf>,
    closed: AtomicBool,
}

impl ProxyState {
    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    async fn send(&self, value: &Value) -> Result<()> {
        let body = serde_json::to_vec(value)
            .map_err(|e| BridgeError::new(ErrorCode::Internal, e.to_string()))?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut w = self.writer.lock().await;
        w.write_all(header.as_bytes())
            .await
            .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
        w.write_all(&body)
            .await
            .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
        w.flush()
            .await
            .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
    }
}

async fn handle_client(
    stream: TcpStream,
    client: DaemonClient,
    session_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
) -> Result<()> {
    let (mut reader, writer) = stream.into_split();
    let state = Arc::new(ProxyState {
        seq: AtomicU64::new(1),
        writer: Mutex::new(writer),
        closed: AtomicBool::new(false),
    });

    // Event pump: poll daemon events and forward as DAP events.
    let pump_state = state.clone();
    let pump_client = client.clone();
    let pump_sid = session_id.clone();
    let pump = tokio::spawn(async move {
        let mut cursor = 0u64;
        loop {
            if pump_state.closed.load(Ordering::SeqCst) {
                break;
            }
            let mut params = json!({ "after": cursor, "timeoutMs": 5000 });
            if let Some(s) = &pump_sid {
                params["sessionId"] = json!(s);
            }
            match pump_client.call("events.wait", params).await {
                Ok(ev) => {
                    if let Some(id) = ev.get("event_id").and_then(|v| v.as_u64()) {
                        cursor = id;
                    }
                    let event_msg = json!({
                        "seq": pump_state.next_seq(),
                        "type": "event",
                        "event": ev.get("kind").cloned().unwrap_or(json!("output")),
                        "body": ev.get("body").cloned().unwrap_or(Value::Null),
                    });
                    if pump_state.send(&event_msg).await.is_err() {
                        break;
                    }
                }
                Err(_) => {
                    // Timeout or transient error: keep polling unless closed.
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
    });

    let result = client_loop(
        &mut reader,
        &state,
        &client,
        session_id.as_deref(),
        host.as_deref(),
        port,
    )
    .await;
    state.closed.store(true, Ordering::SeqCst);
    pump.abort();
    result
}

async fn client_loop(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    state: &Arc<ProxyState>,
    client: &DaemonClient,
    session_id: Option<&str>,
    host: Option<&str>,
    port: Option<u16>,
) -> Result<()> {
    let mut buf = Vec::with_capacity(8192);
    loop {
        let message = match read_dap_message(reader, &mut buf).await? {
            Some(m) => m,
            None => return Ok(()),
        };
        let kind = message.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if kind != "request" {
            continue; // responses/requests from client other than requests ignored
        }
        let command = message
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let request_seq = message.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
        let arguments = message.get("arguments").cloned().unwrap_or(json!({}));

        let (success, body, error_msg) =
            dispatch_dap(client, session_id, command, arguments, host, port).await;
        let response = json!({
            "seq": state.next_seq(),
            "type": "response",
            "request_seq": request_seq,
            "command": command,
            "success": success,
            "body": if success { body } else { Value::Null },
            "message": if success { Value::Null } else { json!(error_msg) },
        });
        state.send(&response).await?;

        if command == "disconnect" {
            return Ok(());
        }
    }
}

/// Map a DAP command to a daemon RPC call.
async fn dispatch_dap(
    client: &DaemonClient,
    session_id: Option<&str>,
    command: &str,
    arguments: Value,
    default_host: Option<&str>,
    default_port: Option<u16>,
) -> (bool, Value, String) {
    // Local commands handled without the daemon.
    match command {
        "initialize" => {
            // Advertise the capabilities the proxy actually forwards.
            let caps: Vec<(&str, bool)> = vec![
                ("supportsConditionalBreakpoints", true),
                ("supportsHitConditionalBreakpoints", true),
                ("supportsLogPoints", true),
                ("supportsEvaluateForHovers", true),
                ("supportsValueFormattingOptions", true),
                ("supportTerminateDebuggee", true),
                ("supportsClipboardContext", true),
                ("supportsVariablePaging", true),
            ];
            let body = Value::Object(
                caps.into_iter()
                    .map(|(k, v)| (k.to_string(), Value::Bool(v)))
                    .collect(),
            );
            return (true, body, String::new());
        }
        "configurationDone" => return (true, json!({}), String::new()),
        _ => {}
    }

    let (method, mut params) = match command {
        "attach" => {
            // Proxy attach: create a session from DAP attach arguments when
            // possible; otherwise require an existing session.
            let mut p = json!({ "transport": "websocket" });
            let h = arguments
                .get("host")
                .and_then(|v| v.as_str())
                .or(default_host);
            if let Some(h) = h {
                p["host"] = json!(h);
            }
            let port = arguments
                .get("port")
                .and_then(|v| v.as_u64())
                .or_else(|| default_port.map(|v| v as u64));
            if let Some(port) = port {
                p["port"] = json!(port);
            }
            p["attach"] = arguments.clone();
            ("session.attach", p)
        }
        "launch" => {
            let exe = arguments
                .get("program")
                .or_else(|| arguments.get("runtimeExecutable"))
                .and_then(|v| v.as_str());
            match exe {
                Some(e) => {
                    let args: Vec<String> = arguments
                        .get("args")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    (
                        "session.launch_stdio",
                        json!({ "executable": e, "args": args, "dapCommand": "launch", "establish": arguments }),
                    )
                }
                None => {
                    return (
                        false,
                        Value::Null,
                        "launch requires 'program' in arguments".to_string(),
                    );
                }
            }
        }
        "disconnect" => ("session.disconnect", json!({})),
        "threads" => ("inspect.threads", json!({})),
        "stackTrace" => {
            let mut p = json!({});
            if let Some(t) = arguments.get("threadId").and_then(|v| v.as_i64()) {
                p["threadId"] = json!(t);
            }
            ("inspect.stack", p)
        }
        "scopes" => {
            let frame = arguments.get("frameId").and_then(|v| v.as_i64());
            match frame {
                Some(f) => ("inspect.scopes", json!({ "frameId": f })),
                None => return (false, Value::Null, "frameId required".into()),
            }
        }
        "variables" => {
            let reference = arguments.get("variablesReference").and_then(|v| v.as_i64());
            match reference {
                Some(r) => {
                    let mut p = json!({ "variablesReference": r });
                    if let Some(s) = arguments.get("start").and_then(|v| v.as_i64()) {
                        p["start"] = json!(s);
                    }
                    if let Some(c) = arguments.get("count").and_then(|v| v.as_i64()) {
                        p["count"] = json!(c);
                    }
                    ("inspect.variables", p)
                }
                None => return (false, Value::Null, "variablesReference required".into()),
            }
        }
        "evaluate" => {
            let expr = arguments.get("expression").and_then(|v| v.as_str());
            match expr {
                Some(e) => {
                    let mut p = json!({ "expression": e });
                    if let Some(f) = arguments.get("frameId").and_then(|v| v.as_i64()) {
                        p["frameId"] = json!(f);
                    }
                    if let Some(c) = arguments.get("context").and_then(|v| v.as_str()) {
                        p["context"] = json!(c);
                    }
                    ("inspect.evaluate", p)
                }
                None => return (false, Value::Null, "expression required".into()),
            }
        }
        "setBreakpoints" => {
            let source = arguments
                .get("source")
                .and_then(|s| s.get("path"))
                .and_then(|v| v.as_str());
            let bps = arguments.get("breakpoints").cloned().unwrap_or(json!([]));
            match source {
                Some(s) => (
                    "breakpoints.set",
                    json!({ "source": s, "breakpoints": bps }),
                ),
                None => return (false, Value::Null, "source.path required".into()),
            }
        }
        "setExceptionBreakpoints" => ("breakpoints.setExceptionBreakpoints", arguments),
        "continue" => {
            let mut p = json!({});
            if let Some(t) = arguments.get("threadId").and_then(|v| v.as_i64()) {
                p["threadId"] = json!(t);
            }
            ("execution.continue", p)
        }
        "pause" => {
            let mut p = json!({});
            if let Some(t) = arguments.get("threadId").and_then(|v| v.as_i64()) {
                p["threadId"] = json!(t);
            }
            ("execution.pause", p)
        }
        "next" => step_map(arguments, "execution.stepOver"),
        "stepIn" => step_map(arguments, "execution.stepInto"),
        "stepOut" => step_map(arguments, "execution.stepOut"),
        other => {
            return (
                false,
                Value::Null,
                format!("unsupported DAP command '{other}'"),
            );
        }
    };

    if let Some(sid) = session_id {
        params["sessionId"] = json!(sid);
    }

    match client.call(method, params).await {
        Ok(data) => (true, data, String::new()),
        Err(e) => (
            false,
            Value::Null,
            format!("{}: {}", e.code.as_str(), e.message),
        ),
    }
}

fn step_map(arguments: Value, method: &'static str) -> (&'static str, Value) {
    let mut p = json!({});
    if let Some(t) = arguments.get("threadId").and_then(|v| v.as_i64()) {
        p["threadId"] = json!(t);
    }
    (method, p)
}

/// Read one `Content-Length` framed DAP message. Returns None on EOF.
async fn read_dap_message(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    buf: &mut Vec<u8>,
) -> Result<Option<Value>> {
    // Read headers byte-by-byte until \r\n\r\n (bounded).
    let mut header = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let n = reader
            .read(&mut byte)
            .await
            .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
        if n == 0 {
            return Ok(None);
        }
        header.push(byte[0]);
        if header.len() > 8192 {
            return Err(BridgeError::new(
                ErrorCode::TransportProtocolError,
                "DAP header too large",
            ));
        }
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let header_str = String::from_utf8_lossy(&header);
    let mut content_length = None;
    for line in header_str.lines() {
        if let Some(rest) = line.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse::<usize>().ok();
        }
    }
    let len = content_length.ok_or_else(|| {
        BridgeError::new(ErrorCode::TransportProtocolError, "missing Content-Length")
    })?;
    if len > MAX_DAP_MESSAGE {
        return Err(BridgeError::new(
            ErrorCode::TransportProtocolError,
            "DAP message too large",
        ));
    }
    buf.clear();
    buf.resize(len, 0);
    reader
        .read_exact(buf)
        .await
        .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
    let value: Value = serde_json::from_slice(buf).map_err(|e| {
        BridgeError::new(
            ErrorCode::TransportProtocolError,
            format!("invalid DAP JSON: {e}"),
        )
    })?;
    Ok(Some(value))
}
