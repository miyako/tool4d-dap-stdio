use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::ipc::IpcRequest;
use super::server::DaemonState;
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::core::session::{DebugSession, TargetInfo};
use crate::core::state::{ProcessOwnership, TargetKind};
use crate::dap::message::commands;
use crate::process::launcher::{LaunchSpec, spawn_captured};
use crate::process::readiness::{DEFAULT_DEBUGGER_PORT, debugger_port_from_project};
use crate::transport::envelope::EnvelopeMode;
use crate::transport::{StdioSpec, TcpTransport, WebSocketTransport};

/// Dispatch one IPC method call. Returns the JSON `result` payload.
pub async fn dispatch(state: &DaemonState, request: &IpcRequest) -> Result<Value> {
    let params = &request.params;
    // Server-side security gates (§15.4); the CLI enforces the same rules
    // client-side for early failure.
    match request.method.as_str() {
        "session.launch" | "session.launch_stdio" if !state.allow_process_launch => {
            return Err(BridgeError::new(
                ErrorCode::PermissionDenied,
                "process launch disabled by security policy",
            ));
        }
        "inspect.evaluate" if !state.allow_evaluate => {
            return Err(BridgeError::new(
                ErrorCode::PermissionDenied,
                "evaluation disabled by security policy",
            ));
        }
        _ => {}
    }
    match request.method.as_str() {
        "ping" => Ok(json!({
            "instanceId": state.instance_id,
            "protocolVersion": super::ipc::IPC_PROTOCOL_VERSION,
            "sessions": state.manager.list().await.len(),
        })),
        "daemon.shutdown" => {
            state
                .shutdown_requested
                .store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({ "stopping": true }))
        }
        "session.list" => {
            let sessions = state.manager.list().await;
            let mut out = Vec::new();
            for s in sessions {
                out.push(serde_json::to_value(s.status().await).unwrap_or(Value::Null));
            }
            Ok(json!({ "sessions": out }))
        }
        "session.attach" => session_attach(state, params).await,
        "session.launch_stdio" => session_launch_stdio(state, params).await,
        "session.launch" => session_launch_tcp(state, params).await,
        "session.status" => {
            let s = resolve_session(state, params).await?;
            Ok(serde_json::to_value(s.status().await).unwrap_or(Value::Null))
        }
        "session.capabilities" => {
            let s = resolve_session(state, params).await?;
            Ok(serde_json::to_value(s.capabilities().await).unwrap_or(Value::Null))
        }
        "session.disconnect" => {
            let s = resolve_session(state, params).await?;
            // Send a real DAP disconnect before tearing down when possible.
            let _ = s.disconnect().await;
            state.manager.remove(&s.id).await;
            Ok(json!({ "disconnected": s.id }))
        }
        "breakpoints.set" => {
            let s = resolve_session(state, params).await?;
            let source = req_str(params, "source")?;
            // Users pass local paths; the adapter expects remote ones (§16.2).
            let remote = state
                .source_map
                .to_remote(source)
                .unwrap_or_else(|| source.to_string());
            let points = params
                .get("breakpoints")
                .and_then(|b| b.as_array())
                .cloned()
                .ok_or_else(|| {
                    BridgeError::new(ErrorCode::InvalidArgument, "breakpoints must be an array")
                })?;
            let result = s.set_breakpoints(&remote, points.clone()).await?;
            tracing::debug!(%remote, ?points, ?result, "breakpoints.set");
            Ok(result)
        }
        "breakpoints.list" => {
            let s = resolve_session(state, params).await?;
            let mut bps = s.breakpoints().await;
            annotate_breakpoints(&mut bps, &state.source_map);
            Ok(json!({ "breakpoints": bps }))
        }
        "breakpoints.clear" => {
            let s = resolve_session(state, params).await?;
            let sources: Vec<String> = match params.get("source").and_then(|v| v.as_str()) {
                Some(src) => vec![
                    state
                        .source_map
                        .to_remote(src)
                        .unwrap_or_else(|| src.to_string()),
                ],
                None => s.breakpoint_sources().await,
            };
            for src in &sources {
                s.set_breakpoints(src, Vec::new()).await?;
            }
            // Report local paths to the caller.
            let cleared: Vec<String> = sources
                .iter()
                .map(|src| {
                    state
                        .source_map
                        .to_local(src)
                        .unwrap_or_else(|| src.clone())
                })
                .collect();
            Ok(json!({ "cleared": cleared }))
        }
        "breakpoints.setExceptionBreakpoints" => {
            let s = resolve_session(state, params).await?;
            let filters = params.get("filters").cloned().unwrap_or(json!([]));
            Ok(s.set_exception_breakpoints(filters).await?)
        }
        "breakpoints.remove" => {
            let s = resolve_session(state, params).await?;
            let source = req_str(params, "source")?;
            let remote = state
                .source_map
                .to_remote(source)
                .unwrap_or_else(|| source.to_string());
            // DAP replaces the whole set per source; remove matching lines
            // locally and resend the remainder.
            let remove_lines: Vec<u64> = params
                .get("lines")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_u64()).collect())
                .unwrap_or_default();
            let current = s.breakpoints().await;
            let mut kept: Vec<Value> = Vec::new();
            for bp in current {
                if bp.get("source").and_then(|v| v.as_str()) == Some(remote.as_str()) {
                    let line = bp.get("line").and_then(|v| v.as_u64()).unwrap_or(0);
                    if !remove_lines.contains(&line) {
                        kept.push(json!({
                            "line": line,
                            "condition": bp.get("condition"),
                            "hitCondition": bp.get("hitCondition"),
                        }));
                    }
                }
            }
            Ok(s.set_breakpoints(&remote, kept).await?)
        }
        "execution.continue" => exec_control(state, params, ExecOp::Continue).await,
        "execution.pause" => exec_control(state, params, ExecOp::Pause).await,
        "execution.stepOver" => exec_control(state, params, ExecOp::StepOver).await,
        "execution.stepInto" => exec_control(state, params, ExecOp::StepInto).await,
        "execution.stepOut" => exec_control(state, params, ExecOp::StepOut).await,
        "inspect.threads" => {
            let s = resolve_session(state, params).await?;
            Ok(s.threads().await?)
        }
        "inspect.stack" => {
            let s = resolve_session(state, params).await?;
            let thread_id = thread_id_param(params, &s).await?;
            let mut v = s.stack_trace(thread_id).await?;
            annotate_stack(&mut v, &state.source_map);
            Ok(v)
        }
        "inspect.scopes" => {
            let s = resolve_session(state, params).await?;
            let frame_id = params
                .get("frameId")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| {
                    BridgeError::new(ErrorCode::InvalidArgument, "frameId is required")
                })?;
            Ok(s.scopes(frame_id).await?)
        }
        "inspect.variables" => {
            let s = resolve_session(state, params).await?;
            let reference = params
                .get("variablesReference")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| {
                    BridgeError::new(ErrorCode::InvalidArgument, "variablesReference is required")
                })?;
            Ok(s.variables(
                reference,
                params.get("start").and_then(|v| v.as_i64()),
                params.get("count").and_then(|v| v.as_i64()),
            )
            .await?)
        }
        "inspect.evaluate" => {
            let s = resolve_session(state, params).await?;
            let expression = req_str(params, "expression")?;
            Ok(s.evaluate(
                expression,
                params.get("frameId").and_then(|v| v.as_i64()),
                params.get("context").and_then(|v| v.as_str()),
            )
            .await?)
        }
        "events.list" => {
            let s = resolve_session(state, params).await?;
            let after = params.get("after").and_then(|v| v.as_u64()).unwrap_or(0);
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            Ok(json!({ "events": s.events_since(after, limit).await }))
        }
        "events.wait" => {
            let s = resolve_session(state, params).await?;
            let kind = params.get("kind").and_then(|v| v.as_str());
            let after = params.get("after").and_then(|v| v.as_u64()).unwrap_or(0);
            let timeout = Duration::from_millis(
                params
                    .get("timeoutMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30_000),
            );
            let event = s.wait_for_event(kind, after, timeout).await?;
            Ok(serde_json::to_value(event).unwrap_or(Value::Null))
        }
        "execution.waitForStop" => {
            let s = resolve_session(state, params).await?;
            let after = params.get("after").and_then(|v| v.as_u64()).unwrap_or(0);
            let timeout = Duration::from_millis(
                params
                    .get("timeoutMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(30_000),
            );
            let event = s.wait_for_stop(after, timeout).await?;
            Ok(serde_json::to_value(event).unwrap_or(Value::Null))
        }
        "snapshot.get" => {
            let session = resolve_session(state, params).await?;
            snapshot::collect(session.as_ref()).await
        }
        other => Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("unknown method '{other}'"),
        )),
    }
}

fn req_str<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| BridgeError::new(ErrorCode::InvalidArgument, format!("'{key}' is required")))
}

async fn resolve_session(state: &DaemonState, params: &Value) -> Result<Arc<DebugSession>> {
    let requested = params.get("sessionId").and_then(|v| v.as_str());
    state.manager.resolve(requested).await
}

/// Pick a thread id: explicit param, else the stopped thread from state.
async fn thread_id_param(params: &Value, session: &DebugSession) -> Result<i64> {
    if let Some(t) = params.get("threadId").and_then(|v| v.as_i64()) {
        return Ok(t);
    }
    let status = session.status().await;
    status
        .execution
        .thread_id
        .ok_or_else(|| BridgeError::new(ErrorCode::InvalidArgument, "threadId is required"))
}

async fn session_attach(state: &DaemonState, params: &Value) -> Result<Value> {
    let timeout = Duration::from_millis(
        params
            .get("timeoutMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(15_000),
    );
    let envelope = params
        .get("envelope")
        .and_then(|v| v.as_str())
        .map(EnvelopeMode::parse)
        .transpose()?
        .unwrap_or_default();
    let attach_args = params.get("attach").cloned().unwrap_or_else(|| json!({}));

    let transport_kind = params
        .get("transport")
        .and_then(|v| v.as_str())
        .unwrap_or("websocket");

    let target = TargetInfo {
        kind: guess_kind(params),
        process_ownership: ProcessOwnership::AttachedExternal,
        executable: None,
        endpoint: params
            .get("endpoint")
            .and_then(|v| v.as_str())
            .map(String::from),
    };

    let session = match transport_kind {
        "websocket" | "ws" => {
            let url = websocket_url(params)?;
            let transport = WebSocketTransport::connect(&url, envelope).await?;
            let id = state.manager.new_session_id();
            DebugSession::attach(id, transport, attach_args, target, timeout).await?
        }
        "tcp" | "tcp-lines" => {
            let addr = params
                .get("endpoint")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(|| {
                    let host = params
                        .get("host")
                        .and_then(|v| v.as_str())
                        .unwrap_or("127.0.0.1");
                    let port = params.get("port").and_then(|v| v.as_u64())? as u16;
                    Some(format!("{host}:{port}"))
                })
                .ok_or_else(|| {
                    BridgeError::new(
                        ErrorCode::InvalidArgument,
                        "tcp transport needs endpoint or host+port",
                    )
                })?;
            // `tcp` is Content-Length framed DAP — the framing the real 4D
            // Server speaks on --dap (Phase 0, 4d-debugger extension).
            // `tcp-lines` keeps the JSON-lines hypothesis available.
            let transport = TcpTransport::connect(&addr, transport_kind == "tcp", envelope)
                .await
                .map_err(|e| crate::transport::map_connect_error(&e))?;
            let id = state.manager.new_session_id();
            DebugSession::attach(id, transport, attach_args, target, timeout).await?
        }
        other => {
            return Err(BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("unsupported transport '{other}'"),
            ));
        }
    };

    state.manager.insert(session.clone()).await;
    Ok(serde_json::to_value(session.status().await).unwrap_or(Value::Null))
}

fn websocket_url(params: &Value) -> Result<String> {
    if let Some(url) = params.get("url").and_then(|v| v.as_str()) {
        return Ok(url.to_string());
    }
    let host = params
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("127.0.0.1");
    // Explicit debugger port wins; `serverPort` is used as a provisional
    // fallback until Phase 0 confirms the real port relationship.
    let port = params
        .get("port")
        .or_else(|| params.get("serverPort"))
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            BridgeError::new(
                ErrorCode::InvalidArgument,
                "websocket transport needs port or serverPort",
            )
        })? as u16;
    let scheme = params.get("tls").and_then(|v| v.as_bool()).unwrap_or(false);
    let scheme = if scheme { "wss" } else { "ws" };
    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("/");
    Ok(format!("{scheme}://{host}:{port}{path}"))
}

fn guess_kind(params: &Value) -> TargetKind {
    match params.get("kind").and_then(|v| v.as_str()).unwrap_or("") {
        "4d" => TargetKind::FourD,
        "4d-server" => TargetKind::FourDServer,
        "tool4d" => TargetKind::Tool4d,
        _ => TargetKind::Unknown,
    }
}

async fn session_launch_stdio(state: &DaemonState, params: &Value) -> Result<Value> {
    let timeout = Duration::from_millis(
        params
            .get("timeoutMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(15_000),
    );
    let executable = req_str(params, "executable")?.to_string();
    let mut args: Vec<String> = params
        .get("args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if params.get("dap").and_then(|v| v.as_bool()).unwrap_or(true)
        && !args.iter().any(|a| a == "--dap")
    {
        args.push("--dap".to_string());
    }
    let env: Vec<(String, String)> = params
        .get("env")
        .and_then(|v| v.as_object())
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let spec = StdioSpec {
        program: executable.clone(),
        args,
        env,
        cwd: params.get("cwd").and_then(|v| v.as_str()).map(String::from),
    };
    let command = match params
        .get("dapCommand")
        .and_then(|v| v.as_str())
        .unwrap_or("attach")
    {
        "launch" => commands::LAUNCH,
        _ => commands::ATTACH,
    };
    let establish_args = params
        .get("establish")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let target = TargetInfo {
        kind: guess_kind(params),
        process_ownership: ProcessOwnership::LaunchedByBridge,
        executable: Some(executable),
        endpoint: None,
    };
    let id = state.manager.new_session_id();
    let session =
        DebugSession::launch_stdio(id, spec, command, establish_args, target, timeout).await?;
    state.manager.insert(session.clone()).await;
    Ok(serde_json::to_value(session.status().await).unwrap_or(Value::Null))
}

/// Launch a 4D Server with `--dap` and attach over its TCP DAP endpoint.
///
/// This mirrors the reference `4d-debugger` VS Code extension (Phase 0):
/// spawn `<server> --project <path> --dap [execArgs]`, wait for the DAP
/// listener (signalled by `DAP_READY` on stdout, or by the port accepting
/// connections), then speak Content-Length-framed DAP on
/// `host:port` (default 19815, or `publication_port + 2` from the
/// project's `settings.4DSettings`).
async fn session_launch_tcp(state: &DaemonState, params: &Value) -> Result<Value> {
    let timeout = Duration::from_millis(
        params
            .get("startupTimeoutMs")
            .or_else(|| params.get("timeoutMs"))
            .and_then(|v| v.as_u64())
            .unwrap_or(60_000),
    );
    let executable = req_str(params, "executable")?.to_string();
    let project = req_str(params, "project")?.to_string();
    let exec_args: Vec<String> = params
        .get("args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let env: Vec<(String, String)> = params
        .get("env")
        .and_then(|v| v.as_object())
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();

    // Argument order matches the reference extension:
    // `--project <path> --dap [execArgs...]`.
    let mut args = vec![
        "--project".to_string(),
        project.clone(),
        "--dap".to_string(),
    ];
    args.extend(exec_args);
    let spec = LaunchSpec {
        executable: executable.clone(),
        args,
        env,
        cwd: params.get("cwd").and_then(|v| v.as_str()).map(String::from),
        dap_flag: false,
    };
    let spawned = spawn_captured(&spec).await?;

    let host = params
        .get("host")
        .and_then(|v| v.as_str())
        .unwrap_or("127.0.0.1")
        .to_string();
    let port = params
        .get("port")
        .and_then(|v| v.as_u64())
        .map(|v| v as u16)
        .or_else(|| debugger_port_from_project(&project))
        .unwrap_or(DEFAULT_DEBUGGER_PORT);
    let addr = format!("{host}:{port}");
    let endpoint = format!("tcp://{addr}");

    let envelope = params
        .get("envelope")
        .and_then(|v| v.as_str())
        .map(EnvelopeMode::parse)
        .transpose()?
        .unwrap_or_default();

    let mut stdout_lines = spawned.stdout_lines;
    let mut child = spawned.child;
    let (exit_tx, exit_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let code = child.wait().await.ok().and_then(|s| s.code());
        let _ = exit_tx.send(code);
    });

    let content_length = params
        .get("transport")
        .and_then(|v| v.as_str())
        .map(|t| t != "tcp-lines")
        .unwrap_or(true);

    // Readiness: the reference extension waits for `DAP_READY` on stdout,
    // then connects to the TCP endpoint. We additionally poll the port so
    // builds that don't print the marker still work.
    let deadline = tokio::time::Instant::now() + timeout;
    let mut saw_ready_marker = false;
    let transport = loop {
        // Drain any queued stdout lines; DAP_READY short-circuits the wait.
        while let Ok(line) = stdout_lines.try_recv() {
            if line.contains("DAP_READY") {
                saw_ready_marker = true;
            }
        }
        match TcpTransport::connect(&addr, content_length, envelope).await {
            Ok(t) => break t,
            Err(e) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(BridgeError::new(
                        ErrorCode::ConnectionTimeout,
                        format!(
                            "timed out waiting for 4D DAP endpoint {addr} (DAP_READY seen: {saw_ready_marker}, last error: {e})"
                        ),
                    ));
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
    };
    // Keep draining stdout so the child never blocks on a full pipe; lines
    // are already mirrored into `stdout_tail` by the launcher.
    tokio::spawn(async move { while stdout_lines.recv().await.is_some() {} });

    let command = match params
        .get("dapCommand")
        .and_then(|v| v.as_str())
        .unwrap_or("attach")
    {
        "launch" => commands::LAUNCH,
        _ => commands::ATTACH,
    };
    let establish_args = params
        .get("establish")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let target = TargetInfo {
        kind: guess_kind(params),
        process_ownership: ProcessOwnership::LaunchedByBridge,
        executable: Some(executable),
        endpoint: Some(endpoint),
    };
    let id = state.manager.new_session_id();
    let session = DebugSession::attach_spawned(
        id,
        transport,
        command,
        establish_args,
        target,
        Duration::from_millis(
            params
                .get("timeoutMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(15_000),
        ),
        exit_rx,
    )
    .await?;
    state.manager.insert(session.clone()).await;
    Ok(serde_json::to_value(session.status().await).unwrap_or(Value::Null))
}

enum ExecOp {
    Continue,
    Pause,
    StepOver,
    StepInto,
    StepOut,
}

async fn exec_control(state: &DaemonState, params: &Value, op: ExecOp) -> Result<Value> {
    let s = resolve_session(state, params).await?;
    let thread_id = params.get("threadId").and_then(|v| v.as_i64());
    let result = match op {
        ExecOp::Continue => s.continue_exec(thread_id).await?,
        ExecOp::Pause => s.pause(thread_id).await?,
        ExecOp::StepOver | ExecOp::StepInto | ExecOp::StepOut => {
            let tid = thread_id_param(params, &s).await?;
            match op {
                ExecOp::StepOver => s.next(tid).await?,
                ExecOp::StepInto => s.step_in(tid).await?,
                _ => s.step_out(tid).await?,
            }
        }
    };

    // Optionally wait for the subsequent stopped/terminated event (§9.7).
    if params
        .get("waitForStop")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let after = params.get("after").and_then(|v| v.as_u64()).unwrap_or(0);
        let timeout = Duration::from_millis(
            params
                .get("timeoutMs")
                .and_then(|v| v.as_u64())
                .unwrap_or(30_000),
        );
        let event = s.wait_for_event(Some("stopped"), after, timeout).await?;
        return Ok(json!({
            "control": result,
            "stop": serde_json::to_value(event).unwrap_or(Value::Null),
        }));
    }
    Ok(result)
}

/// Composite snapshot (§9C): bounded, partial results with per-section
/// status; never fabricates missing data.
mod snapshot {
    use serde_json::{Value, json};

    use crate::core::errors::Result;
    use crate::core::session::DebugSession;

    pub async fn collect(session: &DebugSession) -> Result<Value> {
        let mut sections = serde_json::Map::new();
        let mut warnings = Vec::new();

        sections.insert(
            "status".into(),
            serde_json::to_value(session.status().await).unwrap_or(Value::Null),
        );

        // Stack trace for the stopped thread, if any.
        let status = session.status().await;
        if let Some(tid) = status.execution.thread_id {
            match session.stack_trace(tid).await {
                Ok(stack) => {
                    sections.insert("stackTrace".into(), stack);
                }
                Err(e) => {
                    warnings.push(format!("stackTrace unavailable: {}", e.code.as_str()));
                    sections.insert(
                        "stackTrace".into(),
                        json!({ "error": e.code.as_str(), "message": e.message }),
                    );
                }
            }
        } else {
            warnings.push("no stopped thread; stackTrace skipped".into());
        }

        let events = session.events_since(0, 50).await;
        sections.insert("recentEvents".into(), json!(events));

        if !warnings.is_empty() {
            sections.insert("warnings".into(), json!(warnings));
        }
        sections.insert("partial".into(), json!(!warnings.is_empty()));
        Ok(Value::Object(sections))
    }
}

// ----- source path mapping helpers (§16.1–16.2) -----

/// Add `localPath` beside each breakpoint's remote `source` path. The
/// adapter's original path is preserved verbatim (§16.1).
fn annotate_breakpoints(breakpoints: &mut [Value], map: &crate::source_map::SourceMap) {
    if map.is_empty() {
        return;
    }
    for bp in breakpoints.iter_mut() {
        let Some(obj) = bp.as_object_mut() else {
            continue;
        };
        let Some(source) = obj.get("source").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(local) = map.to_local(source) {
            obj.insert("localPath".to_string(), json!(local));
        }
    }
}

/// Add `localPath` inside each stack frame's `source` object.
fn annotate_stack(value: &mut Value, map: &crate::source_map::SourceMap) {
    if map.is_empty() {
        return;
    }
    let Some(frames) = value.get_mut("stackFrames").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for frame in frames.iter_mut() {
        let Some(source) = frame.get_mut("source").and_then(|v| v.as_object_mut()) else {
            continue;
        };
        let Some(path) = source
            .get("path")
            .and_then(|v| v.as_str())
            .map(String::from)
        else {
            continue;
        };
        if let Some(local) = map.to_local(&path) {
            source.insert("localPath".to_string(), json!(local));
        }
    }
}
