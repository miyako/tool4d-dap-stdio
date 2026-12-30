use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::{Mutex, Notify};

use super::errors::{BridgeError, ErrorCode, Result};

/// Bounded event history retained per session.
pub const DEFAULT_EVENT_HISTORY: usize = 512;

/// One brokered debugger event with a stable cursor id.
#[derive(Debug, Clone, Serialize)]
pub struct BrokerEvent {
    /// Daemon/session-scoped monotonically increasing id usable as a cursor.
    pub event_id: u64,
    pub session_id: String,
    pub timestamp: String,
    /// DAP event name, e.g. `stopped`, `output`, `terminated`.
    pub kind: String,
    /// DAP `body` payload, preserved verbatim.
    pub body: Option<Value>,
    /// Raw DAP sequence number for correlation with transcripts.
    pub dap_seq: u64,
}

/// Bounded, cursor-addressable event history plus change notification.
/// Shared by the session (writer) and waiters (readers).
pub struct EventBroker {
    inner: Mutex<BrokerInner>,
    notify: Notify,
    capacity: usize,
    next_id: AtomicU64,
}

struct BrokerInner {
    history: VecDeque<BrokerEvent>,
    first_retained_id: u64,
    closed: bool,
}

impl EventBroker {
    pub fn new(capacity: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(BrokerInner {
                history: VecDeque::with_capacity(capacity),
                first_retained_id: 1,
                closed: false,
            }),
            notify: Notify::new(),
            capacity,
            next_id: AtomicU64::new(1),
        })
    }

    /// Append an event. Returns the assigned event id.
    pub async fn publish(
        &self,
        session_id: &str,
        kind: &str,
        body: Option<Value>,
        dap_seq: u64,
    ) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let event = BrokerEvent {
            event_id: id,
            session_id: session_id.to_string(),
            timestamp: chrono_like_now(),
            kind: kind.to_string(),
            body,
            dap_seq,
        };
        let mut inner = self.inner.lock().await;
        if inner.history.len() >= self.capacity {
            inner.history.pop_front();
            inner.first_retained_id = inner.history.front().map(|e| e.event_id).unwrap_or(id + 1);
        }
        inner.history.push_back(event);
        drop(inner);
        self.notify.notify_waiters();
        id
    }

    /// Mark the broker closed (session terminated). Waiters wake and see it.
    pub async fn close(&self) {
        self.inner.lock().await.closed = true;
        self.notify.notify_waiters();
    }

    /// Events with `event_id > after`, up to `limit`.
    pub async fn since(&self, after: u64, limit: usize) -> Vec<BrokerEvent> {
        let inner = self.inner.lock().await;
        inner
            .history
            .iter()
            .filter(|e| e.event_id > after)
            .take(limit)
            .cloned()
            .collect()
    }

    /// Oldest retained event id, for `EVENT_HISTORY_GAP` detection.
    pub async fn oldest_retained(&self) -> u64 {
        self.inner
            .lock()
            .await
            .history
            .front()
            .map(|e| e.event_id)
            .unwrap_or_else(|| self.next_id.load(Ordering::SeqCst))
    }

    /// Wait for the next event matching `kind` (or any event when `None`)
    /// with `event_id > after`. Returns the event or a timeout error that is
    /// distinguishable from session termination (§7.4).
    pub async fn wait_for(
        self: &Arc<Self>,
        session_id: &str,
        kind: Option<&str>,
        after: u64,
        timeout: Duration,
    ) -> Result<BrokerEvent> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            // Check retained history first so an event that arrived between
            // calls is never missed.
            {
                let inner = self.inner.lock().await;
                if let Some(event) = inner
                    .history
                    .iter()
                    .find(|e| {
                        e.session_id == session_id
                            && e.event_id > after
                            && kind.is_none_or(|k| e.kind == k)
                    })
                    .cloned()
                {
                    return Ok(event);
                }
                if inner.closed {
                    return Err(BridgeError::new(
                        ErrorCode::SessionTerminated,
                        "session terminated while waiting for event",
                    ));
                }
            }

            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(BridgeError::new(
                    ErrorCode::DapRequestTimeout,
                    format!(
                        "timed out after {}s waiting for event",
                        timeout.as_secs_f64()
                    ),
                ));
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let remaining = deadline.saturating_duration_since(now);
            if tokio::time::timeout(remaining, notified).await.is_err() {
                return Err(BridgeError::new(
                    ErrorCode::DapRequestTimeout,
                    format!(
                        "timed out after {}s waiting for event",
                        timeout.as_secs_f64()
                    ),
                ));
            }
        }
    }
}

fn chrono_like_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
