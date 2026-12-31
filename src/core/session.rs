use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock, mpsc, oneshot};
use tokio::task::JoinHandle;

use super::capabilities::CapabilitySet;
use super::errors::{BridgeError, ErrorCode, Result};
use super::events::EventBroker;
use super::state::{ExecutionState, Lifecycle, Ownership, ProcessOwnership, TargetKind};
use crate::dap::client::{self, DapClient, RawEvent};
use crate::dap::message::commands;
use crate::transport::{StdioSpec, StdioTransport, Transport};

/// Default per-request timeout (§17.1).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Public session snapshot returned by `status` (§8.2).
#[derive(Debug, Clone, Serialize)]
pub struct SessionStatus {
    pub session_id: String,
    pub state: Lifecycle,
    pub target: TargetInfo,
    pub connected_at: String,
    pub last_event_id: u64,
    pub capabilities: CapabilitySet,
    pub execution: ExecutionState,
    pub ownership: Ownership,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetInfo {
    pub kind: TargetKind,
    pub process_ownership: ProcessOwnership,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Process id, when the bridge started the target. The bridge leaves
    /// that process running on disconnect, so callers need it to stop it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

#[derive(Debug)]
struct Inner {
    lifecycle: Lifecycle,
    execution: ExecutionState,
    capabilities: CapabilitySet,
    ownership: Ownership,
    target: TargetInfo,
    connected_at: String,
    last_event_id: u64,
    /// Event id of the most recent `stopped` event (0 = none yet).
    last_stop_event_id: u64,
}

/// One live debugger session: DAP client + event broker + lifecycle state.
pub struct DebugSession {
    pub id: String,
    pub broker: Arc<EventBroker>,
    dap: DapClient,
    inner: Arc<RwLock<Inner>>,
    /// Verified breakpoint state per source path, as last reported by the
    /// adapter. DAP `setBreakpoints` replaces the whole set for a source.
    breakpoints: RwLock<std::collections::BTreeMap<String, Vec<Value>>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    client_task: Mutex<Option<JoinHandle<()>>>,
    /// Receives the launched child's exit status, if the bridge spawned it.
    exit_rx: Mutex<Option<oneshot::Receiver<Option<i32>>>>,
    request_timeout: Duration,
}

impl DebugSession {
    async fn build(
        id: String,
        target: TargetInfo,
        dap: DapClient,
        client_task: JoinHandle<()>,
        events_rx: mpsc::Receiver<RawEvent>,
        exit_rx: Option<oneshot::Receiver<Option<i32>>>,
        request_timeout: Duration,
    ) -> Arc<Self> {
        let session = Arc::new(Self {
            id,
            broker: EventBroker::new(super::events::DEFAULT_EVENT_HISTORY),
            dap,
            inner: Arc::new(RwLock::new(Inner {
                lifecycle: Lifecycle::Disconnected,
                execution: ExecutionState::default(),
                capabilities: CapabilitySet::default(),
                ownership: Ownership::Available,
                target,
                connected_at: now_rfc3339(),
                last_event_id: 0,
                last_stop_event_id: 0,
            })),
            breakpoints: RwLock::new(std::collections::BTreeMap::new()),
            tasks: Mutex::new(Vec::new()),
            client_task: Mutex::new(Some(client_task)),
            exit_rx: Mutex::new(exit_rx),
            request_timeout,
        });

        // Event forwarder: broker history + lifecycle bookkeeping.
        let broker = session.broker.clone();
        let inner = session.inner.clone();
        let sid = session.id.clone();
        let handle = tokio::spawn(async move {
            let mut rx = events_rx;
            while let Some(raw) = rx.recv().await {
                {
                    // Publish while holding the state lock: a waiter woken
                    // by this event must not read the state from before it.
                    let mut inner = inner.write().await;
                    let id = broker
                        .publish(&sid, &raw.event, raw.body.clone(), raw.seq)
                        .await;
                    inner.last_event_id = id;
                    match raw.event.as_str() {
                        "stopped" => {
                            inner.lifecycle = Lifecycle::Stopped;
                            inner.execution.stopped = true;
                            inner.execution.running = false;
                            inner.execution.stop_generation += 1;
                            inner.last_stop_event_id = id;
                            if let Some(body) = &raw.body {
                                inner.execution.reason = body
                                    .get("reason")
                                    .and_then(|v| v.as_str())
                                    .map(String::from);
                                inner.execution.description = body
                                    .get("description")
                                    .and_then(|v| v.as_str())
                                    .map(String::from);
                                inner.execution.thread_id =
                                    body.get("threadId").and_then(|v| v.as_i64());
                            }
                        }
                        "continued" => {
                            inner.lifecycle = Lifecycle::Running;
                            inner.execution.running = true;
                            inner.execution.stopped = false;
                        }
                        "terminated" | "exited" => {
                            inner.lifecycle = Lifecycle::Terminated;
                            inner.execution.running = false;
                            inner.execution.stopped = false;
                            broker.close().await;
                        }
                        _ => {}
                    }
                }
            }
            broker.close().await;
        });
        session.tasks.lock().await.push(handle);
        session
    }

    async fn track_task(&self, handle: JoinHandle<()>) {
        self.tasks.lock().await.push(handle);
    }

    async fn set_lifecycle(&self, state: Lifecycle) {
        self.inner.write().await.lifecycle = state;
    }

    /// Run `initialize` then the session-establishing request (`attach` or
    /// `launch` arguments already encoded by the caller).
    async fn handshake(&self, establish_command: &str, arguments: Value) -> Result<()> {
        self.set_lifecycle(Lifecycle::Initializing).await;
        let init_body = self.dap.initialize(self.request_timeout).await?;
        {
            let mut inner = self.inner.write().await;
            inner.capabilities = CapabilitySet::from_initialize_body(&init_body);
        }
        self.dap
            .request_body(establish_command, arguments, self.request_timeout)
            .await?;
        // DAP handshake completion: the adapter announces `initialized`,
        // then the client answers `configurationDone`. Without it some
        // adapters never bind breakpoints or start a launched target.
        // Wait briefly for the event (it may already be in history), then
        // send configurationDone; failures are non-fatal so adapters with
        // nonstandard flows can still be used.
        let _ = self
            .wait_for_event(Some("initialized"), 0, Duration::from_millis(500))
            .await;
        let _ = self.configuration_done().await;
        self.set_lifecycle(Lifecycle::Ready).await;
        {
            let mut inner = self.inner.write().await;
            inner.ownership = Ownership::OwnedByThisBridge;
        }
        Ok(())
    }

    /// Attach over an already-connected transport.
    pub async fn attach<T>(
        id: String,
        transport: T,
        attach_arguments: Value,
        target: TargetInfo,
        request_timeout: Duration,
    ) -> Result<Arc<Self>>
    where
        T: Transport + 'static,
    {
        let parts = client::spawn(transport, 1024);
        let session = Self::build(
            id,
            target,
            parts.client,
            parts.task,
            parts.events_rx,
            None,
            request_timeout,
        )
        .await;
        session.set_lifecycle(Lifecycle::Connecting).await;
        session.set_lifecycle(Lifecycle::TransportConnected).await;
        if let Err(e) = session.handshake(commands::ATTACH, attach_arguments).await {
            session.set_lifecycle(Lifecycle::Failed).await;
            session.shutdown().await;
            return Err(e);
        }
        Ok(session)
    }

    /// Attach to a process the bridge spawned, with the establishing
    /// request the caller chose (used by TCP launch, where the DAP channel
    /// is a separate socket from the process's stdout). Hand over the exit
    /// status with [`Self::track_exit`] once this succeeds.
    pub async fn attach_spawned<T>(
        id: String,
        transport: T,
        establish_command: &str,
        attach_arguments: Value,
        target: TargetInfo,
        request_timeout: Duration,
    ) -> Result<Arc<Self>>
    where
        T: Transport + 'static,
    {
        let parts = client::spawn(transport, 1024);
        let session = Self::build(
            id,
            target,
            parts.client,
            parts.task,
            parts.events_rx,
            None,
            request_timeout,
        )
        .await;
        session.set_lifecycle(Lifecycle::Connecting).await;
        session.set_lifecycle(Lifecycle::TransportConnected).await;
        if let Err(e) = session.handshake(establish_command, attach_arguments).await {
            session.set_lifecycle(Lifecycle::Failed).await;
            session.shutdown().await;
            return Err(e);
        }
        Ok(session)
    }

    /// Report this child's exit status through `process_exit_status`.
    pub async fn track_exit(&self, exit_rx: oneshot::Receiver<Option<i32>>) {
        *self.exit_rx.lock().await = Some(exit_rx);
    }

    /// Launch a target process speaking DAP over stdio pipes.
    ///
    /// `establish_arguments` is the DAP `attach`/`launch` body sent after
    /// `initialize`; for stdio-DAP adapters this is typically the attach
    /// request carrying process/session hints.
    pub async fn launch_stdio(
        id: String,
        spec: StdioSpec,
        establish_command: &str,
        establish_arguments: Value,
        mut target: TargetInfo,
        request_timeout: Duration,
    ) -> Result<Arc<Self>> {
        let (transport, mut child) = StdioTransport::spawn(&spec, Default::default()).await?;
        target.pid = child.id();
        // Supervisor: wait for exit, report status, never kill on our behalf.
        let (exit_tx, exit_rx) = oneshot::channel();
        let supervisor = tokio::spawn(async move {
            let status = child.wait().await.ok().and_then(|s| s.code());
            let _ = exit_tx.send(status);
        });

        let parts = client::spawn(transport, 1024);
        let session = Self::build(
            id,
            target,
            parts.client,
            parts.task,
            parts.events_rx,
            Some(exit_rx),
            request_timeout,
        )
        .await;
        session.track_task(supervisor).await;
        session.set_lifecycle(Lifecycle::Connecting).await;
        session.set_lifecycle(Lifecycle::TransportConnected).await;
        if let Err(e) = session
            .handshake(establish_command, establish_arguments)
            .await
        {
            session.set_lifecycle(Lifecycle::Failed).await;
            session.shutdown().await;
            return Err(e);
        }
        Ok(session)
    }

    // ----- state accessors -----

    pub async fn lifecycle(&self) -> Lifecycle {
        self.inner.read().await.lifecycle
    }

    pub async fn status(&self) -> SessionStatus {
        let inner = self.inner.read().await;
        SessionStatus {
            session_id: self.id.clone(),
            state: inner.lifecycle,
            target: inner.target.clone(),
            connected_at: inner.connected_at.clone(),
            last_event_id: inner.last_event_id,
            capabilities: inner.capabilities.clone(),
            execution: inner.execution.clone(),
            ownership: inner.ownership,
        }
    }

    pub async fn capabilities(&self) -> CapabilitySet {
        self.inner.read().await.capabilities.clone()
    }

    /// Latest event id retained by the broker (cursor for `events --after`).
    pub async fn last_event_id(&self) -> u64 {
        self.inner.read().await.last_event_id
    }

    /// Where a wait starts when the caller gave no cursor. Normally "from
    /// now on" (issue #3), but a caller waiting for a stop while the
    /// debuggee is already stopped wants that stop: 4D usually stops before
    /// a separate `wait` call can arrive (issue #11).
    pub async fn default_wait_cursor(&self, kind: Option<&str>) -> u64 {
        let inner = self.inner.read().await;
        if kind == Some("stopped") && inner.execution.stopped {
            inner.last_stop_event_id.saturating_sub(1)
        } else {
            inner.last_event_id
        }
    }

    /// All recorded breakpoints, each annotated with its `source`.
    pub async fn breakpoints(&self) -> Vec<Value> {
        let map = self.breakpoints.read().await;
        let mut out = Vec::new();
        for (source, points) in map.iter() {
            for p in points {
                let mut v = p.clone();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("source".to_string(), Value::from(source.clone()));
                }
                out.push(v);
            }
        }
        out
    }

    /// Sources with recorded breakpoint state.
    pub async fn breakpoint_sources(&self) -> Vec<String> {
        self.breakpoints.read().await.keys().cloned().collect()
    }

    /// Exit status of a bridge-launched process, if it has exited.
    pub async fn process_exit_status(&self) -> Option<Option<i32>> {
        let mut guard = self.exit_rx.lock().await;
        match guard.as_mut() {
            Some(rx) => match rx.try_recv() {
                Ok(status) => {
                    *guard = None;
                    Some(status)
                }
                Err(_) => None,
            },
            None => None,
        }
    }

    // ----- DAP operations -----

    async fn require_active(&self) -> Result<()> {
        let state = self.lifecycle().await;
        if state == Lifecycle::Terminated
            || state == Lifecycle::Failed
            || state == Lifecycle::Disconnected
        {
            return Err(BridgeError::new(
                ErrorCode::SessionTerminated,
                format!("session is {state:?}"),
            ));
        }
        Ok(())
    }

    async fn require_stopped(&self) -> Result<()> {
        self.require_active().await?;
        let inner = self.inner.read().await;
        if !inner.execution.stopped {
            return Err(BridgeError::new(
                ErrorCode::SessionNotStopped,
                "the debuggee is running; this inspection requires a stopped state",
            ));
        }
        Ok(())
    }

    /// `line_offset` compensates adapter-side line-table shifts (the 4D
    /// adapter reserves up to two method-header lines, issue #2). It is
    /// applied to the wire request only; stored breakpoints stay in
    /// file-accurate line space so list/remove round-trip cleanly.
    pub async fn set_breakpoints(
        &self,
        source_path: &str,
        points: Vec<Value>,
        line_offset: u64,
    ) -> Result<Value> {
        self.require_active().await?;
        let wire_points: Vec<Value> = if line_offset == 0 {
            points.clone()
        } else {
            points
                .iter()
                .map(|p| {
                    let mut p = p.clone();
                    if let Some(l) = p.get("line").and_then(|v| v.as_u64()) {
                        p["line"] = serde_json::json!(l + line_offset);
                    }
                    p
                })
                .collect()
        };
        let body = self
            .dap
            .request_body(
                commands::SET_BREAKPOINTS,
                serde_json::json!({
                    "source": { "path": source_path },
                    "breakpoints": wire_points,
                }),
                self.request_timeout,
            )
            .await?;
        if let Some(bps) = body.get("breakpoints").and_then(|b| b.as_array()) {
            // Adapters may return bare verification entries (e.g. the 4D
            // server returns only {"verified": true}). Merge the requested
            // point metadata back in positionally so list/remove/clear
            // can reason about lines and conditions.
            let merged: Vec<Value> = bps
                .iter()
                .enumerate()
                .map(|(i, bp)| {
                    let mut bp = bp.clone();
                    if let (Some(obj), Some(req)) = (bp.as_object_mut(), points.get(i)) {
                        for key in ["line", "condition", "hitCondition", "logMessage"] {
                            if !obj.contains_key(key)
                                && let Some(v) = req.get(key)
                            {
                                obj.insert(key.to_string(), v.clone());
                            }
                        }
                    }
                    bp
                })
                .collect();
            self.breakpoints
                .write()
                .await
                .insert(source_path.to_string(), merged);
        }
        Ok(body)
    }

    pub async fn set_exception_breakpoints(&self, filters: Value) -> Result<Value> {
        self.require_active().await?;
        self.dap
            .request_body(
                commands::SET_EXCEPTION_BREAKPOINTS,
                serde_json::json!({ "filters": filters }),
                self.request_timeout,
            )
            .await
    }

    pub async fn configuration_done(&self) -> Result<Value> {
        self.require_active().await?;
        self.dap
            .request_body(
                commands::CONFIGURATION_DONE,
                Value::Null,
                self.request_timeout,
            )
            .await
    }

    pub async fn threads(&self) -> Result<Value> {
        self.require_active().await?;
        self.dap
            .request_body(commands::THREADS, Value::Null, self.request_timeout)
            .await
    }

    pub async fn stack_trace(&self, thread_id: i64) -> Result<Value> {
        self.require_stopped().await?;
        self.dap
            .request_body(
                commands::STACK_TRACE,
                serde_json::json!({ "threadId": thread_id }),
                self.request_timeout,
            )
            .await
    }

    pub async fn scopes(&self, frame_id: i64) -> Result<Value> {
        self.require_stopped().await?;
        self.dap
            .request_body(
                commands::SCOPES,
                serde_json::json!({ "frameId": frame_id }),
                self.request_timeout,
            )
            .await
    }

    pub async fn variables(
        &self,
        variables_reference: i64,
        start: Option<i64>,
        count: Option<i64>,
    ) -> Result<Value> {
        self.require_stopped().await?;
        let mut args = serde_json::json!({ "variablesReference": variables_reference });
        if let Some(s) = start {
            args["start"] = Value::from(s);
        }
        if let Some(c) = count {
            args["count"] = Value::from(c);
        }
        self.dap
            .request_body(commands::VARIABLES, args, self.request_timeout)
            .await
    }

    pub async fn evaluate(
        &self,
        expression: &str,
        frame_id: Option<i64>,
        context: Option<&str>,
    ) -> Result<Value> {
        // Unlike stack/scope inspection, `evaluate` does not require a
        // stopped debuggee: the real 4D adapter accepts it while running
        // (verified live — this is also how the reference extension's
        // "Attach and Run" triggers project code). Arbitrary code
        // execution is gated by the daemon-side allow_evaluate profile.
        self.require_active().await?;
        let mut args = serde_json::json!({ "expression": expression });
        if let Some(f) = frame_id {
            args["frameId"] = Value::from(f);
        }
        if let Some(c) = context {
            args["context"] = Value::from(c);
        }
        self.dap
            .request_body(commands::EVALUATE, args, self.request_timeout)
            .await
    }

    /// `continue` is non-blocking by default; callers wait via the broker.
    ///
    /// DAP requires `threadId`. Without it 4D resumes but ignores every
    /// later breakpoint until the next attach (issue #10).
    pub async fn continue_exec(&self, thread_id: i64) -> Result<Value> {
        self.resume(thread_id, commands::CONTINUE).await
    }

    pub async fn pause(&self, thread_id: i64) -> Result<Value> {
        self.require_active().await?;
        self.dap
            .request_body(
                commands::PAUSE,
                serde_json::json!({ "threadId": thread_id }),
                self.request_timeout,
            )
            .await
    }

    pub async fn next(&self, thread_id: i64) -> Result<Value> {
        self.resume(thread_id, commands::NEXT).await
    }

    pub async fn step_in(&self, thread_id: i64) -> Result<Value> {
        self.resume(thread_id, commands::STEP_IN).await
    }

    pub async fn step_out(&self, thread_id: i64) -> Result<Value> {
        self.resume(thread_id, commands::STEP_OUT).await
    }

    /// Send a request that resumes execution.
    ///
    /// 4D never emits `continued` (issue #4), so the request itself is the
    /// only sign that execution restarted. 4D also sends the next `stopped`
    /// event *before* the reply (issue #8), so the session is marked
    /// running before sending; marking it afterwards would erase that stop.
    async fn resume(&self, thread_id: i64, command: &str) -> Result<Value> {
        self.require_active().await?;
        let before = {
            let mut inner = self.inner.write().await;
            let before = (inner.lifecycle, inner.execution.clone());
            inner.execution.running = true;
            inner.execution.stopped = false;
            if inner.lifecycle == Lifecycle::Stopped {
                inner.lifecycle = Lifecycle::Running;
            }
            before
        };
        let result = self
            .dap
            .request_body(
                command,
                serde_json::json!({ "threadId": thread_id }),
                self.request_timeout,
            )
            .await;
        // A refused request did not resume anything: put the state back,
        // unless an event has changed it meanwhile. A timeout is not a
        // refusal; 4D answers late when the resumed code blocks.
        if let Err(e) = &result
            && e.code != ErrorCode::DapRequestTimeout
        {
            let (lifecycle, execution) = before;
            let mut inner = self.inner.write().await;
            if inner.execution.stop_generation == execution.stop_generation
                && !inner.lifecycle.is_terminal()
            {
                inner.lifecycle = lifecycle;
                inner.execution = execution;
            }
        }
        result
    }

    /// Disconnect the DAP session. Never terminates the debuggee unless the
    /// caller explicitly requested it (§5.4).
    pub async fn disconnect(&self) -> Result<()> {
        self.set_lifecycle(Lifecycle::Disconnecting).await;
        let _ = self.dap.shutdown().await;
        self.broker.close().await;
        self.set_lifecycle(Lifecycle::Disconnected).await;
        if let Some(task) = self.client_task.lock().await.take() {
            task.abort();
        }
        Ok(())
    }

    /// Abort everything (daemon shutdown path).
    pub async fn shutdown(&self) {
        self.dap.shutdown().await;
        self.broker.close().await;
        for task in self.tasks.lock().await.drain(..) {
            task.abort();
        }
        if let Some(task) = self.client_task.lock().await.take() {
            task.abort();
        }
        self.set_lifecycle(Lifecycle::Failed).await;
    }

    // ----- event waits -----

    /// Wait for a `stopped` event newer than `after`.
    pub async fn wait_for_stop(
        &self,
        after: u64,
        timeout: Duration,
    ) -> Result<super::events::BrokerEvent> {
        self.broker
            .wait_for(&self.id, Some("stopped"), after, timeout)
            .await
    }

    /// Wait for any event newer than `after`.
    pub async fn wait_for_event(
        &self,
        kind: Option<&str>,
        after: u64,
        timeout: Duration,
    ) -> Result<super::events::BrokerEvent> {
        self.broker.wait_for(&self.id, kind, after, timeout).await
    }

    pub async fn events_since(&self, after: u64, limit: usize) -> Vec<super::events::BrokerEvent> {
        self.broker.since(after, limit).await
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
