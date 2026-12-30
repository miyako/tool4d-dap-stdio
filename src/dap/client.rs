use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use super::message::{Message, commands};
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::transport::Transport;

/// Commands the client loop accepts from callers.
enum ClientCommand {
    Request {
        seq: u64,
        command: String,
        arguments: Value,
        reply: oneshot::Sender<Result<Message>>,
    },
    Shutdown,
}

/// Handle to a running DAP client. Cheap to clone; all requests share the
/// same transport and sequence space.
#[derive(Clone)]
pub struct DapClient {
    cmd_tx: mpsc::Sender<ClientCommand>,
}

/// Events emitted by the adapter for the session event broker.
#[derive(Debug, Clone)]
pub struct RawEvent {
    pub event: String,
    pub body: Option<Value>,
    pub seq: u64,
}

pub struct DapClientParts {
    pub client: DapClient,
    /// Stream of raw DAP events (also used for diagnostics).
    pub events_rx: mpsc::Receiver<RawEvent>,
    pub task: JoinHandle<()>,
}

/// Spawn the client loop owning `transport`. Returns a handle plus the event
/// receiver that the session layer feeds into its event broker.
pub fn spawn<T>(transport: T, event_buffer: usize) -> DapClientParts
where
    T: Transport + 'static,
{
    let (cmd_tx, cmd_rx) = mpsc::channel::<ClientCommand>(64);
    let (events_tx, events_rx) = mpsc::channel::<RawEvent>(event_buffer);
    let task = tokio::spawn(run_loop(transport, cmd_rx, events_tx));
    DapClientParts {
        client: DapClient { cmd_tx },
        events_rx,
        task,
    }
}

impl DapClient {
    /// Send a DAP request and wait for its response, bounded by `timeout`.
    /// Responses are correlated by `request_seq`; multiple requests may be
    /// outstanding concurrently.
    pub async fn request(
        &self,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Message> {
        let seq = NEXT_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(ClientCommand::Request {
                seq,
                command: command.to_string(),
                arguments,
                reply: reply_tx,
            })
            .await
            .map_err(|_| {
                BridgeError::new(ErrorCode::TransportProtocolError, "DAP client loop closed")
            })?;

        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(BridgeError::new(
                ErrorCode::TransportProtocolError,
                "DAP client loop dropped the request",
            )),
            Err(_) => Err(BridgeError::new(
                ErrorCode::DapRequestTimeout,
                format!(
                    "timed out after {}s waiting for '{command}'",
                    timeout.as_secs_f64()
                ),
            )),
        }
    }

    /// Send a request expected to succeed; returns the response `body`.
    pub async fn request_body(
        &self,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let response = self.request(command, arguments, timeout).await?;
        if response.success == Some(false) {
            let detail = response
                .error_body()
                .map(|b| b.to_string())
                .unwrap_or_else(|| "request failed".to_string());
            return Err(BridgeError::new(
                ErrorCode::DapProtocolError,
                format!("'{command}' failed: {detail}"),
            )
            .details(serde_json::json!({ "dapError": response.error_body() })));
        }
        Ok(response.body.unwrap_or(Value::Null))
    }

    /// Fire-and-forget shutdown of the client loop.
    pub async fn shutdown(&self) {
        let _ = self.cmd_tx.send(ClientCommand::Shutdown).await;
    }
}

static NEXT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

async fn run_loop<T>(
    mut transport: T,
    mut cmd_rx: mpsc::Receiver<ClientCommand>,
    events_tx: mpsc::Sender<RawEvent>,
) where
    T: Transport + 'static,
{
    let mut pending: HashMap<u64, oneshot::Sender<Result<Message>>> = HashMap::new();
    let recv_done = false;

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(ClientCommand::Request { seq, command, arguments, reply }) => {
                        let message = Message::request(seq, &command, arguments);
                        if let Err(e) = transport.send(&message).await {
                            let _ = reply.send(Err(e));
                            if pending.is_empty() {
                                // Transport is broken; nothing else can succeed.
                                drain_pending(&mut pending, ErrorCode::TransportProtocolError, "transport send failed");
                                break;
                            }
                            continue;
                        }
                        pending.insert(seq, reply);
                    }
                    Some(ClientCommand::Shutdown) | None => break,
                }
            }
            incoming = transport.recv(), if !recv_done => {
                match incoming {
                    Ok(Some(message)) => {
                        if message.is_response() {
                            if let Some(request_seq) = message.request_seq {
                                if let Some(reply) = pending.remove(&request_seq) {
                                    let _ = reply.send(Ok(message));
                                } else {
                                    debug!(seq = message.seq, request_seq, "response for unknown request");
                                }
                            } else {
                                warn!("response without request_seq");
                            }
                        } else if message.is_event() {
                            let raw = RawEvent {
                                event: message.event.clone().unwrap_or_default(),
                                body: message.body.clone(),
                                seq: message.seq,
                            };
                            // If the broker is full, drop the event but keep
                            // the loop alive; history is bounded by design.
                            let _ = events_tx.try_send(raw);
                        } else {
                            debug!(?message, "ignoring non-request/response/event DAP message");
                        }
                    }
                    Ok(None) => {
                        drain_pending(&mut pending, ErrorCode::TransportProtocolError, "transport closed");
                        // Keep serving nothing; wait for shutdown.
                        cmd_rx.close();
                        let _ = cmd_rx.recv().await;
                        break;
                    }
                    Err(e) => {
                        drain_pending(&mut pending, e.code, &e.message);
                        cmd_rx.close();
                        let _ = cmd_rx.recv().await;
                        break;
                    }
                }
            }
            else => break,
        }
    }

    let _ = transport.close().await;
}

fn drain_pending(
    pending: &mut HashMap<u64, oneshot::Sender<Result<Message>>>,
    code: ErrorCode,
    message: &str,
) {
    for (_, reply) in pending.drain() {
        let _ = reply.send(Err(BridgeError::new(code, message)));
    }
}

/// Convenience wrappers for the DAP requests this bridge issues.
impl DapClient {
    pub async fn initialize(&self, timeout: Duration) -> Result<Value> {
        self.request_body(
            commands::INITIALIZE,
            serde_json::json!({
                "clientID": "4d-debugger",
                "clientName": "4d-debugger",
                "adapterID": "4d",
                "linesStartAt1": true,
                "columnsStartAt1": true,
                "pathFormat": "path",
                "supportsVariableType": true,
                "supportsVariablePaging": true,
                "supportsRunInTerminalRequest": false,
                "locale": "en"
            }),
            timeout,
        )
        .await
    }

    pub async fn attach(&self, arguments: Value, timeout: Duration) -> Result<Value> {
        self.request_body(commands::ATTACH, arguments, timeout)
            .await
    }

    pub async fn disconnect(&self, timeout: Duration) -> Result<Value> {
        self.request_body(
            commands::DISCONNECT,
            serde_json::json!({ "terminateDebuggee": false }),
            timeout,
        )
        .await
    }
}
