//! Optional HTTP/SSE service (DESIGN.md §14, Phase 6).
//!
//! Loopback-only by default. Every endpoint delegates to the same
//! `rpc::dispatch` used by CLI/MCP — there is no second code path (§14.4).

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::daemon::ipc::{IPC_PROTOCOL_VERSION, IpcRequest};
use crate::daemon::rpc;
use crate::daemon::server::DaemonState;

/// Bind and serve the HTTP API until shutdown. Caller must already have
/// validated that the address is loopback unless explicitly overridden.
pub async fn run_http(state: Arc<DaemonState>, addr: &str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| BridgeError::new(ErrorCode::Internal, format!("http bind {addr}: {e}")))?;
    tracing::info!(%addr, "4d-debugger HTTP service listening");
    let app = router(state);
    axum::serve(listener, app)
        .await
        .map_err(|e| BridgeError::new(ErrorCode::Internal, format!("http server failed: {e}")))
}

fn router(state: Arc<DaemonState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/sessions", get(list_sessions).post(create_session))
        .route(
            "/sessions/{id}",
            get(session_status).delete(session_disconnect),
        )
        .route("/sessions/{id}/capabilities", get(capabilities))
        .route(
            "/sessions/{id}/breakpoints",
            get(breakpoints_list)
                .put(breakpoints_set)
                .delete(breakpoints_clear),
        )
        .route("/sessions/{id}/threads", get(threads))
        .route("/sessions/{id}/threads/{tid}/stack", get(stack))
        .route("/sessions/{id}/frames/{fid}/scopes", get(scopes))
        .route("/sessions/{id}/variables/{reference}", get(variables))
        .route("/sessions/{id}/evaluate", post(evaluate))
        .route("/sessions/{id}/continue", post(exec_continue))
        .route("/sessions/{id}/pause", post(exec_pause))
        .route("/sessions/{id}/step-over", post(exec_step_over))
        .route("/sessions/{id}/step-into", post(exec_step_into))
        .route("/sessions/{id}/step-out", post(exec_step_out))
        .route("/sessions/{id}/events", get(events_sse))
        .with_state(state)
}

// ---------- helpers ----------

fn request(method: &str, params: Value) -> IpcRequest {
    IpcRequest {
        protocol_version: IPC_PROTOCOL_VERSION,
        request_id: format!("http_{:016x}", rand()),
        token: None,
        caller: Some("http".to_string()),
        profile: None,
        method: method.to_string(),
        params,
    }
}

fn rand() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ (std::process::id() as u64) << 32
}

async fn call(state: &DaemonState, method: &str, params: Value) -> Response {
    match rpc::dispatch(state, &request(method, params)).await {
        Ok(data) => Json(json!({ "ok": true, "data": data })).into_response(),
        Err(e) => {
            let status = http_status(&e);
            (
                status,
                Json(json!({
                    "ok": false,
                    "error": {
                        "code": e.code.as_str(),
                        "message": e.message,
                    }
                })),
            )
                .into_response()
        }
    }
}

fn http_status(e: &BridgeError) -> StatusCode {
    match e.code {
        ErrorCode::SessionNotFound | ErrorCode::FrameNotFound | ErrorCode::ThreadNotFound => {
            StatusCode::NOT_FOUND
        }
        ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
        ErrorCode::DebuggerOwnershipConflict | ErrorCode::DebuggerAlreadyAttached => {
            StatusCode::CONFLICT
        }
        ErrorCode::InvalidArgument | ErrorCode::ConfigInvalid => StatusCode::BAD_REQUEST,
        ErrorCode::ConnectionTimeout | ErrorCode::DapRequestTimeout => StatusCode::GATEWAY_TIMEOUT,
        ErrorCode::ConnectionRefused | ErrorCode::DebuggerNotAvailable => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn sid(id: &str) -> Value {
    json!({ "sessionId": id })
}

// ---------- handlers ----------

async fn health(State(state): State<Arc<DaemonState>>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "instanceId": state.instance_id,
        "protocolVersion": IPC_PROTOCOL_VERSION,
        "sessions": state.manager.list().await.len(),
    }))
}

async fn list_sessions(State(state): State<Arc<DaemonState>>) -> Response {
    call(&state, "session.list", json!({})).await
}

/// POST /sessions — body is the `session.attach` params object
/// (`transport`, `host`/`port`/`endpoint`/`url`, `attach`, `envelope`).
async fn create_session(
    State(state): State<Arc<DaemonState>>,
    Json(params): Json<Value>,
) -> Response {
    call(&state, "session.attach", params).await
}

async fn session_status(State(state): State<Arc<DaemonState>>, Path(id): Path<String>) -> Response {
    call(&state, "session.status", sid(&id)).await
}

async fn session_disconnect(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Response {
    call(&state, "session.disconnect", sid(&id)).await
}

async fn capabilities(State(state): State<Arc<DaemonState>>, Path(id): Path<String>) -> Response {
    call(&state, "session.capabilities", sid(&id)).await
}

async fn breakpoints_list(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> Response {
    call(&state, "breakpoints.list", sid(&id)).await
}

/// PUT /sessions/{id}/breakpoints — body:
/// `{ "source": "path", "breakpoints": [...] }` (DAP setBreakpoints shape).
async fn breakpoints_set(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(mut params): Json<Value>,
) -> Response {
    if let Some(obj) = params.as_object_mut() {
        obj.insert("sessionId".to_string(), json!(id));
    }
    call(&state, "breakpoints.set", params).await
}

async fn breakpoints_clear(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(params): Json<Value>,
) -> Response {
    let mut params = params;
    if let Some(obj) = params.as_object_mut() {
        obj.insert("sessionId".to_string(), json!(id));
    }
    call(&state, "breakpoints.clear", params).await
}

async fn threads(State(state): State<Arc<DaemonState>>, Path(id): Path<String>) -> Response {
    call(&state, "inspect.threads", sid(&id)).await
}

async fn stack(
    State(state): State<Arc<DaemonState>>,
    Path((id, tid)): Path<(String, i64)>,
) -> Response {
    call(
        &state,
        "inspect.stack",
        json!({ "sessionId": id, "threadId": tid }),
    )
    .await
}

async fn scopes(
    State(state): State<Arc<DaemonState>>,
    Path((id, fid)): Path<(String, i64)>,
) -> Response {
    call(
        &state,
        "inspect.scopes",
        json!({ "sessionId": id, "frameId": fid }),
    )
    .await
}

#[derive(Debug, Deserialize)]
struct VariablesQuery {
    start: Option<i64>,
    count: Option<i64>,
}

async fn variables(
    State(state): State<Arc<DaemonState>>,
    Path((id, reference)): Path<(String, i64)>,
    Query(q): Query<VariablesQuery>,
) -> Response {
    let mut params = json!({ "sessionId": id, "variablesReference": reference });
    if let Some(s) = q.start {
        params["start"] = json!(s);
    }
    if let Some(c) = q.count {
        params["count"] = json!(c);
    }
    call(&state, "inspect.variables", params).await
}

async fn evaluate(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(mut params): Json<Value>,
) -> Response {
    if let Some(obj) = params.as_object_mut() {
        obj.insert("sessionId".to_string(), json!(id));
    }
    call(&state, "inspect.evaluate", params).await
}

macro_rules! exec_route {
    ($name:ident, $method:literal) => {
        async fn $name(
            State(state): State<Arc<DaemonState>>,
            Path(id): Path<String>,
            Json(params): Json<Value>,
        ) -> Response {
            let mut params = params;
            if let Some(obj) = params.as_object_mut() {
                obj.insert("sessionId".to_string(), json!(id));
            }
            call(&state, $method, params).await
        }
    };
}

exec_route!(exec_continue, "execution.continue");
exec_route!(exec_pause, "execution.pause");
exec_route!(exec_step_over, "execution.stepOver");
exec_route!(exec_step_into, "execution.stepInto");
exec_route!(exec_step_out, "execution.stepOut");

#[derive(Debug, Deserialize)]
struct EventsQuery {
    after: Option<u64>,
    kind: Option<String>,
}

/// SSE event feed (§14.3). Each message is a brokered event JSON; the
/// stream ends when the session terminates. `?after=<eventId>` resumes
/// from a cursor; `?kind=stopped` filters.
async fn events_sse(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(q): Query<EventsQuery>,
) -> std::result::Result<Response, (StatusCode, Json<Value>)> {
    let session = state.manager.get(&id).await.map_err(|e| {
        (
            http_status(&e),
            Json(
                json!({ "ok": false, "error": { "code": e.code.as_str(), "message": e.message } }),
            ),
        )
    })?;
    let kind = q.kind;
    let mut cursor = q.after.unwrap_or(0);
    let stream = async_stream::stream! {
        loop {
            match session
                .wait_for_event(kind.as_deref(), cursor, Duration::from_secs(25))
                .await
            {
                Ok(ev) => {
                    cursor = ev.event_id;
                    let payload = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into());
                    yield Ok::<_, Infallible>(
                        Event::default().event(&ev.kind).data(payload),
                    );
                }
                Err(e) if e.code == ErrorCode::DapRequestTimeout => {
                    yield Ok(Event::default().comment("keepalive"));
                }
                Err(_) => break, // session terminated or broker closed
            }
        }
    };
    Ok(Sse::new(stream)
        .keep_alive(
            axum::response::sse::KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keepalive"),
        )
        .into_response())
}
