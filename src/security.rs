use crate::core::errors::{BridgeError, ErrorCode, Result};

/// Permission profile (DESIGN.md §15.3). The effective profile is the
/// intersection of the daemon's configured profile and any profile
/// requested by the client — a client can never elevate its own
/// permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermissionProfile {
    /// Status, capabilities, cached events, inspection when stopped.
    ReadOnly,
    /// Read-only plus stack/scopes/variables and safe evaluation.
    Inspect,
    /// Inspect plus breakpoints and execution control.
    Debug,
    /// Debug plus process launch and process management.
    FullControl,
}

impl PermissionProfile {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "read-only" | "readonly" => Ok(Self::ReadOnly),
            "inspect" => Ok(Self::Inspect),
            "debug" => Ok(Self::Debug),
            "full-control" | "full" => Ok(Self::FullControl),
            other => Err(BridgeError::new(
                ErrorCode::ConfigInvalid,
                format!("unknown permission profile '{other}'"),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Inspect => "inspect",
            Self::Debug => "debug",
            Self::FullControl => "full-control",
        }
    }

    /// Minimum profile required for a daemon RPC method (§15.3).
    /// Unknown methods fall through to `ReadOnly` and are rejected later
    /// by dispatch as unknown.
    pub fn required_for(method: &str) -> Self {
        match method {
            // Process/session establishment is full-control.
            "session.attach" | "session.launch" | "session.launch_stdio" => Self::FullControl,
            // Breakpoints, execution control, and session teardown.
            m if m.starts_with("breakpoints.")
                || m.starts_with("execution.")
                || m == "session.disconnect" =>
            {
                Self::Debug
            }
            // Stack/scope/variable inspection and evaluation.
            m if m.starts_with("inspect.") => Self::Inspect,
            // Everything else (ping, session.list/status/capabilities,
            // events.*, snapshot.get, daemon.*) is read-only.
            _ => Self::ReadOnly,
        }
    }

    /// Effective profile = min(server policy, client request).
    pub fn effective(server: Self, requested: Option<Self>) -> Self {
        match requested {
            Some(r) if r < server => r,
            _ => server,
        }
    }
}
