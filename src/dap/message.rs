use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A single DAP protocol message. DAP messages are JSON objects with a
/// monotonically increasing `seq` and a `type` discriminator
/// (`request`, `response`, or `event`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub seq: u64,
    #[serde(rename = "type")]
    pub kind: MessageKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Request arguments. DAP requests carry `arguments`; responses and
    /// events carry `body`. Keeping them separate matters: adapters that
    /// validate strictly ignore requests without `arguments`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    Request,
    Response,
    Event,
}

impl Message {
    pub fn request(seq: u64, command: &str, arguments: Value) -> Self {
        Self {
            seq,
            kind: MessageKind::Request,
            command: Some(command.to_string()),
            event: None,
            success: None,
            request_seq: None,
            message: None,
            arguments: Some(arguments),
            body: None,
        }
    }

    pub fn event(seq: u64, event: &str, body: Value) -> Self {
        Self {
            seq,
            kind: MessageKind::Event,
            command: None,
            event: Some(event.to_string()),
            success: None,
            request_seq: None,
            message: None,
            arguments: None,
            body: Some(body),
        }
    }

    pub fn is_event(&self) -> bool {
        self.kind == MessageKind::Event
    }

    pub fn is_response(&self) -> bool {
        self.kind == MessageKind::Response
    }

    /// Extract the DAP error object from a failed response body.
    pub fn error_body(&self) -> Option<&Value> {
        self.body.as_ref().filter(|_| self.success == Some(false))
    }
}

/// Well-known DAP command names used by this bridge.
pub mod commands {
    pub const INITIALIZE: &str = "initialize";
    pub const ATTACH: &str = "attach";
    pub const LAUNCH: &str = "launch";
    pub const DISCONNECT: &str = "disconnect";
    pub const SET_BREAKPOINTS: &str = "setBreakpoints";
    pub const SET_EXCEPTION_BREAKPOINTS: &str = "setExceptionBreakpoints";
    pub const SET_FUNCTION_BREAKPOINTS: &str = "setFunctionBreakpoints";
    pub const CONFIGURATION_DONE: &str = "configurationDone";
    pub const THREADS: &str = "threads";
    pub const STACK_TRACE: &str = "stackTrace";
    pub const SCOPES: &str = "scopes";
    pub const VARIABLES: &str = "variables";
    pub const EVALUATE: &str = "evaluate";
    pub const CONTINUE: &str = "continue";
    pub const PAUSE: &str = "pause";
    pub const NEXT: &str = "next";
    pub const STEP_IN: &str = "stepIn";
    pub const STEP_OUT: &str = "stepOut";
    pub const RESTART: &str = "restart";
    pub const TERMINATE: &str = "terminate";
}

/// Well-known DAP event names.
pub mod events {
    pub const INITIALIZED: &str = "initialized";
    pub const STOPPED: &str = "stopped";
    pub const CONTINUED: &str = "continued";
    pub const OUTPUT: &str = "output";
    pub const BREAKPOINT: &str = "breakpoint";
    pub const THREAD: &str = "thread";
    pub const TERMINATED: &str = "terminated";
    pub const EXITED: &str = "exited";
    pub const CAPABILITIES: &str = "capabilities";
    pub const MODULE: &str = "module";
    pub const LOADED_SOURCE: &str = "loadedSource";
    pub const DATA_BREAKPOINT_INFO: &str = "dataBreakpointInfo";
    pub const INVALIDATED: &str = "invalidated";
    pub const MEMORY: &str = "memory";
    pub const MEMORY_GET: &str = "memoryGet";
    pub const MEMORY_RANGE: &str = "memoryRange";
}
