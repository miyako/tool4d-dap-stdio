use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::ipc::IpcRequest;
use super::server::DaemonState;
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::core::session::{DebugSession, TargetInfo};
use crate::core::state::{ProcessOwnership, TargetKind};
use crate::dap::message::commands;
use crate::process::launcher::{LaunchSpec, Supervisor, spawn_captured};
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
            let offset = dap_line_offset(state, source).await;
            let kept: Vec<u64> = points
                .iter()
                .filter_map(|p| p.get("line").and_then(|v| v.as_u64()))
                .collect();
            let stale = stale_class_lines(&s.breakpoints().await, &remote, &kept);
            let mut result = s.set_breakpoints(&remote, points.clone(), offset).await?;
            warn_stale_class_lines(&mut result, &[(source.to_string(), stale)]);
            tracing::debug!(%remote, ?points, ?result, offset, "breakpoints.set");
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
            let current = s.breakpoints().await;
            let mut stale = Vec::new();
            for src in &sources {
                s.set_breakpoints(src, Vec::new(), 0).await?;
                stale.push((src.clone(), stale_class_lines(&current, src, &[])));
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
            let mut result = json!({ "cleared": cleared });
            warn_stale_class_lines(&mut result, &stale);
            Ok(result)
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
            let mut kept_lines: Vec<u64> = Vec::new();
            for bp in &current {
                if bp.get("source").and_then(|v| v.as_str()) == Some(remote.as_str()) {
                    let line = bp.get("line").and_then(|v| v.as_u64()).unwrap_or(0);
                    if !remove_lines.contains(&line) {
                        kept_lines.push(line);
                        kept.push(json!({
                            "line": line,
                            "condition": bp.get("condition"),
                            "hitCondition": bp.get("hitCondition"),
                        }));
                    }
                }
            }
            let offset = dap_line_offset(state, source).await;
            let stale = stale_class_lines(&current, &remote, &kept_lines);
            let mut result = s.set_breakpoints(&remote, kept, offset).await?;
            warn_stale_class_lines(&mut result, &[(source.to_string(), stale)]);
            Ok(result)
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
            let mut frame_id = params.get("frameId").and_then(|v| v.as_i64());
            // While stopped the 4D adapter requires a frameId and
            // silently returns an empty result without one (issue #5).
            // Default to the top stack frame of the stopped thread.
            if frame_id.is_none() && s.status().await.execution.stopped {
                let tid = s.status().await.execution.thread_id;
                if let Some(tid) = tid
                    && let Ok(stack) = s.stack_trace(tid).await
                    && let Some(id) = stack
                        .get("stackFrames")
                        .and_then(|f| f.get(0))
                        .and_then(|f| f.get("id"))
                        .and_then(|v| v.as_i64())
                {
                    frame_id = Some(id);
                }
                if frame_id.is_none() {
                    return Err(BridgeError::new(
                        ErrorCode::InvalidArgument,
                        "frameId is required: the debuggee is stopped but no stack frame is available",
                    ));
                }
            }
            let mut result = s
                .evaluate(
                    expression,
                    frame_id,
                    params.get("context").and_then(|v| v.as_str()),
                )
                .await?;
            warn_doubtful_result(&mut result);
            Ok(result)
        }
        "events.list" => {
            let s = resolve_session(state, params).await?;
            // An omitted `after` means "from now on", not "from the start
            // of retained history" — otherwise wait-style callers get the
            // session's first stale event back (issue #3).
            let after = match params.get("after").and_then(|v| v.as_u64()) {
                Some(a) => a,
                None => s.last_event_id().await,
            };
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(100) as usize;
            Ok(json!({ "events": s.events_since(after, limit).await }))
        }
        "events.wait" => {
            let s = resolve_session(state, params).await?;
            let kind = params.get("kind").and_then(|v| v.as_str());
            let after = match params.get("after").and_then(|v| v.as_u64()) {
                Some(a) => a,
                None => s.default_wait_cursor(kind).await,
            };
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
            let after = match params.get("after").and_then(|v| v.as_u64()) {
                Some(a) => a,
                None => s.default_wait_cursor(Some("stopped")).await,
            };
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

/// Lines to add to a requested breakpoint line before sending it to the
/// 4D adapter (issues #2 and #9). Verified live against 4D Server 21.2 in
/// interpreted mode, for methods and class files: the adapter counts two
/// header lines that are not in the source file, unless the file has its
/// own `//%attributes` line. So a breakpoint sent for file line N binds at:
///
/// - first line `//%attributes ...` -> line N   (add 0)
/// - anything else                  -> line N-2 (add 2)
///
/// Only `.4dm` sources are compensated; unreadable files get 0 (no
/// adjustment) so non-4D sources are never shifted.
async fn dap_line_offset(state: &DaemonState, source: &str) -> u64 {
    if !source.to_ascii_lowercase().ends_with(".4dm") {
        return 0;
    }
    // `source` is normally the caller-facing (local) path; when the
    // caller passed a remote path directly, try its mapped local form.
    let mut candidates = vec![source.to_string()];
    if let Some(local) = state.source_map.to_local(source)
        && local != source
    {
        candidates.push(local);
    }
    for path in candidates {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return header_line_offset(&String::from_utf8_lossy(&bytes));
        }
    }
    0
}

/// Pure classification behind [`dap_line_offset`], split out for tests.
fn header_line_offset(text: &str) -> u64 {
    // Editors may write a byte order mark; it is not part of the line.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text
        .trim_start_matches([' ', '\t'])
        .starts_with("//%attributes")
    {
        0
    } else {
        2
    }
}

/// Add a message to the result's `warnings` array.
fn push_warning(result: &mut Value, message: String) {
    if let Some(obj) = result.as_object_mut()
        && let Some(list) = obj
            .entry("warnings")
            .or_insert_with(|| json!([]))
            .as_array_mut()
    {
        list.push(Value::from(message));
    }
}

/// Point out `evaluate` answers that look like success but may not be
/// (issue #14). Observed on 4D Server 21.2: while running, every
/// expression gives an empty result, valid or not, even `1+1`; while
/// stopped, some errors come back as a text value `"## Error n -10508"`
/// (localized).
fn warn_doubtful_result(result: &mut Value) {
    let Some(value) = result.get("result").and_then(|v| v.as_str()) else {
        return;
    };
    let error_text = value.trim_matches('"').strip_prefix("## ");
    if value.is_empty() {
        push_warning(
            result,
            "4D returned an empty result. While the debuggee is running it does so for every expression, valid or not; an error can appear later as an `exception` stop on the first line of the next method that runs. To read a value, evaluate while stopped.".into(),
        );
    } else if error_text
        .and_then(|t| t.split_whitespace().last())
        .is_some_and(|n| n.parse::<i64>().is_ok())
    {
        push_warning(
            result,
            "This value looks like a 4D error number, so the expression may have failed.".into(),
        );
    }
}

/// Lines of a class file whose breakpoints this request takes away. 4D
/// keeps stopping there until the server restarts (issue #14); breakpoints
/// in methods are removed normally.
fn stale_class_lines(current: &[Value], source: &str, kept: &[u64]) -> Vec<u64> {
    let path = source.replace('\\', "/").to_ascii_lowercase();
    if !(path.contains("/classes/") && path.ends_with(".4dm")) {
        return Vec::new();
    }
    current
        .iter()
        .filter(|bp| bp.get("source").and_then(|v| v.as_str()) == Some(source))
        .filter_map(|bp| bp.get("line").and_then(|v| v.as_u64()))
        .filter(|line| !kept.contains(line))
        .collect()
}

fn warn_stale_class_lines(result: &mut Value, stale: &[(String, Vec<u64>)]) {
    for (source, lines) in stale.iter().filter(|(_, lines)| !lines.is_empty()) {
        push_warning(
            result,
            format!(
                "4D does not remove breakpoints from class files: it can still stop at line(s) {lines:?} of {source}"
            ),
        );
    }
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

/// Thread to resume: explicit param, else the thread that is stopped now.
/// Sending the request without a thread is not an option (issue #10).
async fn resume_thread_param(params: &Value, session: &DebugSession) -> Result<i64> {
    if let Some(t) = params.get("threadId").and_then(|v| v.as_i64()) {
        return Ok(t);
    }
    let execution = session.status().await.execution;
    match execution.thread_id {
        Some(t) if execution.stopped => Ok(t),
        _ => Err(BridgeError::new(
            ErrorCode::SessionNotStopped,
            "no stopped thread to resume; wait for a stop first, or pass a thread id",
        )),
    }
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

    // `tcp` (Content-Length DAP) is the confirmed real-4D transport.
    let transport_kind = params
        .get("transport")
        .and_then(|v| v.as_str())
        .unwrap_or("tcp");

    let target = TargetInfo {
        kind: guess_kind(params),
        process_ownership: ProcessOwnership::AttachedExternal,
        executable: None,
        endpoint: params
            .get("endpoint")
            .and_then(|v| v.as_str())
            .map(String::from),
        pid: None,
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
        pid: None, // filled in by `launch_stdio` once spawned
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
    let envelope = params
        .get("envelope")
        .and_then(|v| v.as_str())
        .map(EnvelopeMode::parse)
        .transpose()?
        .unwrap_or_default();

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

    let mut stdout_lines = spawned.stdout_lines;
    let stderr_tail = spawned.stderr_tail;
    let (supervisor, mut exit_rx) = Supervisor::spawn(spawned.child);
    let pid = supervisor.pid;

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
    let mut transport = loop {
        // Drain any queued stdout lines; DAP_READY short-circuits the wait.
        while let Ok(line) = stdout_lines.try_recv() {
            if line.contains("DAP_READY") {
                saw_ready_marker = true;
            }
        }
        match TcpTransport::connect(&addr, content_length, envelope).await {
            Ok(t) => break t,
            Err(e) => {
                if let Ok(code) = exit_rx.try_recv() {
                    let (stderr, _, _) = stderr_tail.lock().await.snapshot();
                    let status = code.map_or("by signal".to_string(), |c| format!("with code {c}"));
                    return Err(BridgeError::new(
                        ErrorCode::ProcessExited,
                        format!(
                            "the launched process exited {status} before its DAP endpoint {addr} opened"
                        ),
                    )
                    .details(json!({ "pid": pid, "exitCode": code, "stderr": stderr })));
                }
                if tokio::time::Instant::now() >= deadline {
                    let error = BridgeError::new(
                        ErrorCode::ConnectionTimeout,
                        format!(
                            "timed out waiting for 4D DAP endpoint {addr} (DAP_READY seen: {saw_ready_marker}, last error: {e}); if the project publishes on another port, pass --port"
                        ),
                    );
                    return Err(stop_after_failed_launch(supervisor, error).await);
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
        pid,
    };
    let request_timeout = Duration::from_millis(
        params
            .get("timeoutMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(15_000),
    );
    let mut attempt = 1;
    let session = loop {
        let outcome = DebugSession::attach_spawned(
            state.manager.new_session_id(),
            transport,
            command,
            establish_args.clone(),
            target.clone(),
            request_timeout,
        )
        .await;
        let error = match outcome {
            Ok(session) => break session,
            Err(e) => e,
        };
        // 4D opens the port shortly before it accepts a debugger, so now
        // and then the first `initialize` is refused (4D Server 21.2).
        if error.code == ErrorCode::DapProtocolError && attempt < HANDSHAKE_ATTEMPTS {
            attempt += 1;
            tracing::debug!(attempt, %error, "launch: handshake refused, trying again");
            tokio::time::sleep(Duration::from_millis(500)).await;
            if let Ok(t) = TcpTransport::connect(&addr, content_length, envelope).await {
                transport = t;
                continue;
            }
        }
        return Err(stop_after_failed_launch(supervisor, error).await);
    };
    session.track_exit(exit_rx).await;
    state.manager.insert(session.clone()).await;
    Ok(serde_json::to_value(session.status().await).unwrap_or(Value::Null))
}

/// Tries to complete the DAP handshake with a server that is starting.
const HANDSHAKE_ATTEMPTS: u32 = 5;

/// Stop the process a failed launch started. The caller gets no session,
/// so it would have no way to find that process later (issue #12).
async fn stop_after_failed_launch(supervisor: Supervisor, error: BridgeError) -> BridgeError {
    let pid = supervisor.pid;
    supervisor.stop().await;
    error.details(json!({ "pid": pid, "processStopped": true }))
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
    let thread_id = match op {
        ExecOp::Pause => thread_id_param(params, &s).await?,
        _ => resume_thread_param(params, &s).await?,
    };
    // For `--wait`, capture the event cursor *before* issuing the resume
    // request; otherwise a fast stop could already be published by the
    // time we look and the wait would skip the very event we want
    // (issue #3).
    let pre_after = if params
        .get("waitForStop")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        && params.get("after").is_none()
    {
        Some(s.last_event_id().await)
    } else {
        None
    };
    let result = match op {
        ExecOp::Continue => s.continue_exec(thread_id).await?,
        ExecOp::Pause => s.pause(thread_id).await?,
        ExecOp::StepOver => s.next(thread_id).await?,
        ExecOp::StepInto => s.step_in(thread_id).await?,
        ExecOp::StepOut => s.step_out(thread_id).await?,
    };

    // Optionally wait for the subsequent stopped/terminated event (§9.7).
    if params
        .get("waitForStop")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let after = params
            .get("after")
            .and_then(|v| v.as_u64())
            .or(pre_after)
            .unwrap_or(0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoint_line_offset_matches_live_4d_behavior() {
        // Verified against 4D Server 21.2 (interpreted), issues #2 and #9.
        for (text, offset) in [
            ("//%attributes = {}\nvar $a := 1", 0),
            ("\u{feff}//%attributes = {}\nvar $a := 1", 0),
            ("#DECLARE() -> $r : Object\nvar $a := 1", 2),
            ("// comment\n#DECLARE() -> $r : Object", 2),
            ("Class constructor()\n", 2),
            ("var $a := 1\r\nvar $b := 2", 2),
            // //%attributes is only recognized on the first line.
            ("// comment\n//%attributes = {}", 2),
            ("\n//%attributes = {}", 2),
            ("", 2),
        ] {
            assert_eq!(header_line_offset(text), offset, "{text:?}");
        }
    }

    #[test]
    fn removing_class_breakpoints_warns() {
        let class = "/p/Project/Sources/Classes/Invoice.4dm";
        let method = "/p/Project/Sources/Methods/total.4dm";
        let current = [
            json!({ "source": class, "line": 5 }),
            json!({ "source": class, "line": 9 }),
            json!({ "source": method, "line": 3 }),
        ];
        assert_eq!(stale_class_lines(&current, class, &[9, 12]), vec![5]);
        assert_eq!(stale_class_lines(&current, class, &[5, 9]), vec![0; 0]);
        assert_eq!(stale_class_lines(&current, method, &[]), vec![0; 0]);

        let mut result = json!({ "cleared": [class] });
        warn_stale_class_lines(&mut result, &[(method.into(), vec![])]);
        assert!(result.get("warnings").is_none());
        warn_stale_class_lines(&mut result, &[(class.into(), vec![5])]);
        assert!(result["warnings"][0].as_str().unwrap().contains("[5]"));
    }

    #[test]
    fn doubtful_evaluate_results_warn() {
        for (value, warns) in [
            ("", true),
            ("\"## Erreur n° -10508\"", true),
            ("\"\"", false), // an empty text, as 4D returns it
            ("0", false),
            ("\"## Heading\"", false),
        ] {
            let mut result = json!({ "result": value, "variablesReference": 0 });
            warn_doubtful_result(&mut result);
            assert_eq!(result.get("warnings").is_some(), warns, "{value}");
        }
    }
}
