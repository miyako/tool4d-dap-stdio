use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::errors::{BridgeError, ErrorCode, Result};
use super::session::DebugSession;

/// Owns all live debugger sessions in the daemon (DESIGN.md §7.1).
pub struct SessionManager {
    sessions: tokio::sync::RwLock<HashMap<String, Arc<DebugSession>>>,
    next_id: AtomicU64,
}

impl SessionManager {
    pub fn new() -> Self {
        Self {
            sessions: tokio::sync::RwLock::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Generate an opaque session id (`dbg_<random>`). Not derived from
    /// project names or paths (§8.4).
    pub fn new_session_id(&self) -> String {
        let n = self.next_id.fetch_add(1, Ordering::SeqCst);
        let rand = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        format!("dbg_{n:06x}{rand:08x}")
    }

    pub async fn insert(&self, session: Arc<DebugSession>) {
        self.sessions
            .write()
            .await
            .insert(session.id.clone(), session);
    }

    pub async fn get(&self, id: &str) -> Result<Arc<DebugSession>> {
        self.sessions.read().await.get(id).cloned().ok_or_else(|| {
            BridgeError::new(ErrorCode::SessionNotFound, format!("no session '{id}'"))
        })
    }

    /// Resolve `--session` value: explicit id, or the single live session.
    pub async fn resolve(&self, requested: Option<&str>) -> Result<Arc<DebugSession>> {
        match requested {
            Some(id) => self.get(id).await,
            None => {
                let guard = self.sessions.read().await;
                match guard.len() {
                    0 => Err(BridgeError::new(
                        ErrorCode::SessionNotFound,
                        "no active session; pass --session <id> or create one with attach/launch",
                    )),
                    1 => Ok(guard.values().next().unwrap().clone()),
                    _ => Err(BridgeError::new(
                        ErrorCode::InvalidArgument,
                        format!("{} sessions exist; pass --session <id>", guard.len()),
                    )),
                }
            }
        }
    }

    pub async fn remove(&self, id: &str) {
        self.sessions.write().await.remove(id);
    }

    pub async fn list(&self) -> Vec<Arc<DebugSession>> {
        self.sessions.read().await.values().cloned().collect()
    }
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}
