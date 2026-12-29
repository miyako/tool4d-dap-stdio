use serde::Serialize;

/// Session lifecycle states (DESIGN.md §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Disconnected,
    Connecting,
    TransportConnected,
    Initializing,
    Ready,
    Running,
    Stopped,
    Terminated,
    Failed,
    Disconnecting,
}

impl Lifecycle {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Connecting
                | Self::TransportConnected
                | Self::Initializing
                | Self::Ready
                | Self::Running
                | Self::Stopped
                | Self::Disconnecting
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Terminated | Self::Failed | Self::Disconnected)
    }
}

/// Whether the bridge or an external party owns the debuggee process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessOwnership {
    LaunchedByBridge,
    AttachedExternal,
    Unknown,
}

/// What the debuggee is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    #[serde(rename = "4d")]
    FourD,
    #[serde(rename = "4d-server")]
    FourDServer,
    #[serde(rename = "tool4d")]
    Tool4d,
    Unknown,
}

/// Current execution state snapshot (§8.2).
#[derive(Debug, Clone, Serialize)]
pub struct ExecutionState {
    pub running: bool,
    pub stopped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    /// Monotonic count of stopped states observed; incremented on every
    /// `stopped` event (§8.6).
    pub stop_generation: u64,
}

impl Default for ExecutionState {
    fn default() -> Self {
        Self {
            running: false,
            stopped: false,
            reason: None,
            description: None,
            thread_id: None,
            stop_generation: 0,
        }
    }
}

/// Ownership state of the debugger slot (§15.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Ownership {
    Available,
    OwnedByThisBridge,
    OwnedByExternalDebugger,
    Unknown,
}
