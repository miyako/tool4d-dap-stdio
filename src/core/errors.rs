use serde::Serialize;

/// Stable machine-readable error codes (DESIGN.md §10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ErrorCode {
    #[serde(rename = "INVALID_ARGUMENT")]
    InvalidArgument,
    #[serde(rename = "CONFIG_INVALID")]
    ConfigInvalid,
    #[serde(rename = "CONNECTION_REFUSED")]
    ConnectionRefused,
    #[serde(rename = "CONNECTION_TIMEOUT")]
    ConnectionTimeout,
    #[serde(rename = "WEBSOCKET_HANDSHAKE_FAILED")]
    WebsocketHandshakeFailed,
    #[serde(rename = "TRANSPORT_PROTOCOL_ERROR")]
    TransportProtocolError,
    #[serde(rename = "DAP_PROTOCOL_ERROR")]
    DapProtocolError,
    #[serde(rename = "DAP_REQUEST_TIMEOUT")]
    DapRequestTimeout,
    #[serde(rename = "DEBUGGER_NOT_AVAILABLE")]
    DebuggerNotAvailable,
    #[serde(rename = "DEBUGGER_ALREADY_ATTACHED")]
    DebuggerAlreadyAttached,
    #[serde(rename = "DEBUGGER_OWNERSHIP_CONFLICT")]
    DebuggerOwnershipConflict,
    #[serde(rename = "SESSION_NOT_FOUND")]
    SessionNotFound,
    #[serde(rename = "SESSION_NOT_READY")]
    SessionNotReady,
    #[serde(rename = "SESSION_TERMINATED")]
    SessionTerminated,
    #[serde(rename = "SESSION_NOT_STOPPED")]
    SessionNotStopped,
    #[serde(rename = "PROCESS_START_FAILED")]
    ProcessStartFailed,
    #[serde(rename = "PROCESS_EXITED")]
    ProcessExited,
    #[serde(rename = "BREAKPOINT_UNVERIFIED")]
    BreakpointUnverified,
    #[serde(rename = "THREAD_NOT_FOUND")]
    ThreadNotFound,
    #[serde(rename = "FRAME_NOT_FOUND")]
    FrameNotFound,
    #[serde(rename = "VARIABLE_REFERENCE_STALE")]
    VariableReferenceStale,
    #[serde(rename = "EVALUATION_FAILED")]
    EvaluationFailed,
    #[serde(rename = "CAPABILITY_UNSUPPORTED")]
    CapabilityUnsupported,
    #[serde(rename = "OPERATION_CANCELLED")]
    OperationCancelled,
    #[serde(rename = "STALE_STOP")]
    StaleStop,
    #[serde(rename = "EVENT_HISTORY_GAP")]
    EventHistoryGap,
    #[serde(rename = "PERMISSION_DENIED")]
    PermissionDenied,
    #[serde(rename = "DAEMON_UNAVAILABLE")]
    DaemonUnavailable,
    #[serde(rename = "DAEMON_PROTOCOL_ERROR")]
    DaemonProtocolError,
    #[serde(rename = "INTERNAL")]
    Internal,
}

impl ErrorCode {
    /// Process exit code per DESIGN.md §10.2.
    pub fn exit_code(self) -> i32 {
        match self {
            Self::InvalidArgument => 2,
            Self::ConfigInvalid => 3,
            Self::ConnectionRefused
            | Self::ConnectionTimeout
            | Self::WebsocketHandshakeFailed => 4,
            Self::TransportProtocolError | Self::DapProtocolError => 5,
            Self::DapRequestTimeout => 8,
            Self::SessionNotFound => 6,
            Self::SessionNotReady
            | Self::SessionNotStopped
            | Self::SessionTerminated
            | Self::StaleStop
            | Self::VariableReferenceStale
            | Self::FrameNotFound
            | Self::ThreadNotFound
            | Self::BreakpointUnverified
            | Self::EvaluationFailed => 7,
            Self::CapabilityUnsupported => 9,
            Self::PermissionDenied => 1,
            Self::DebuggerOwnershipConflict | Self::DebuggerAlreadyAttached => 10,
            Self::ProcessStartFailed => 11,
            Self::ProcessExited => 12,
            _ => 1,
        }
    }

    pub fn as_str(self) -> &'static str {
        // serde rename values; keep in sync.
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::ConfigInvalid => "CONFIG_INVALID",
            Self::ConnectionRefused => "CONNECTION_REFUSED",
            Self::ConnectionTimeout => "CONNECTION_TIMEOUT",
            Self::WebsocketHandshakeFailed => "WEBSOCKET_HANDSHAKE_FAILED",
            Self::TransportProtocolError => "TRANSPORT_PROTOCOL_ERROR",
            Self::DapProtocolError => "DAP_PROTOCOL_ERROR",
            Self::DapRequestTimeout => "DAP_REQUEST_TIMEOUT",
            Self::DebuggerNotAvailable => "DEBUGGER_NOT_AVAILABLE",
            Self::DebuggerAlreadyAttached => "DEBUGGER_ALREADY_ATTACHED",
            Self::DebuggerOwnershipConflict => "DEBUGGER_OWNERSHIP_CONFLICT",
            Self::SessionNotFound => "SESSION_NOT_FOUND",
            Self::SessionNotReady => "SESSION_NOT_READY",
            Self::SessionTerminated => "SESSION_TERMINATED",
            Self::SessionNotStopped => "SESSION_NOT_STOPPED",
            Self::ProcessStartFailed => "PROCESS_START_FAILED",
            Self::ProcessExited => "PROCESS_EXITED",
            Self::BreakpointUnverified => "BREAKPOINT_UNVERIFIED",
            Self::ThreadNotFound => "THREAD_NOT_FOUND",
            Self::FrameNotFound => "FRAME_NOT_FOUND",
            Self::VariableReferenceStale => "VARIABLE_REFERENCE_STALE",
            Self::EvaluationFailed => "EVALUATION_FAILED",
            Self::CapabilityUnsupported => "CAPABILITY_UNSUPPORTED",
            Self::OperationCancelled => "OPERATION_CANCELLED",
            Self::StaleStop => "STALE_STOP",
            Self::EventHistoryGap => "EVENT_HISTORY_GAP",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::DaemonUnavailable => "DAEMON_UNAVAILABLE",
            Self::DaemonProtocolError => "DAEMON_PROTOCOL_ERROR",
            Self::Internal => "INTERNAL",
        }
    }
}

/// Structured bridge error matching the §10.1 envelope `error` object.
#[derive(Debug, Clone)]
pub struct BridgeError {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: Option<bool>,
    pub details: Option<serde_json::Value>,
}

impl BridgeError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: None,
            details: None,
        }
    }

    pub fn retryable(mut self, retryable: bool) -> Self {
        self.retryable = Some(retryable);
        self
    }

    pub fn details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for BridgeError {}

pub type Result<T> = std::result::Result<T, BridgeError>;
