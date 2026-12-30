use serde::Deserialize;
use serde_json::Value;

use crate::core::errors::{BridgeError, ErrorCode, Result};

/// Scenario file schema version implemented by this build.
pub const SCENARIO_VERSION: u32 = 1;

/// Declarative debugging workflow (DESIGN.md §9B). The schema is validated
/// here; `parser` deserializes into typed steps.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioFile {
    pub version: u32,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub target: Option<ScenarioTarget>,
    #[serde(default)]
    pub breakpoints: Vec<ScenarioBreakpoint>,
    #[serde(default)]
    pub watch: Vec<String>,
    #[serde(default)]
    pub steps: Vec<Value>,
    #[serde(default)]
    pub on_exit: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioTarget {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub executable: Option<String>,
    #[serde(default)]
    pub attach: Option<AttachTarget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachTarget {
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioBreakpoint {
    pub file: String,
    pub line: u32,
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub hit_condition: Option<String>,
}

/// Validate a scenario JSON value against the v1 contract.
pub fn validate_scenario(value: &Value) -> Result<()> {
    let file: ScenarioFile = serde_json::from_value(value.clone()).map_err(|e| {
        BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("scenario schema violation: {e}"),
        )
    })?;
    if file.version != SCENARIO_VERSION {
        return Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!(
                "unsupported scenario version {} (expected {SCENARIO_VERSION})",
                file.version
            ),
        ));
    }
    if let Some(mode) = &file.mode
        && !matches!(mode.as_str(), "launch" | "attach")
    {
        return Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("scenario mode must be 'launch' or 'attach', got '{mode}'"),
        ));
    }
    if let Some(on_exit) = &file.on_exit
        && !matches!(
            on_exit.as_str(),
            "keep-reserved" | "disconnect" | "terminate"
        )
    {
        return Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("unsupported onExit policy '{on_exit}'"),
        ));
    }
    for (i, step) in file.steps.iter().enumerate() {
        validate_step(i, step)?;
    }
    Ok(())
}

fn validate_step(index: usize, step: &Value) -> Result<()> {
    let obj = step.as_object().ok_or_else(|| {
        BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("step {index} must be an object"),
        )
    })?;
    let known = [
        "wait",
        "waitFor",
        "waitForStop",
        "timeoutMs",
        "snapshot",
        "evaluate",
        "assert",
        "step",
        "continue",
        "pause",
        "breakpoints",
    ];
    for key in obj.keys() {
        if !known.contains(&key.as_str()) {
            return Err(BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("step {index}: unknown field '{key}'"),
            ));
        }
    }
    if let Some(wait) = obj.get("wait").and_then(|v| v.as_str())
        && !matches!(
            wait,
            "stopped" | "terminated" | "exited" | "continued" | "output" | "any"
        )
    {
        return Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("step {index}: unknown wait event '{wait}'"),
        ));
    }
    if let Some(assert) = obj.get("assert") {
        let a = assert.as_object().ok_or_else(|| {
            BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("step {index}: assert must be an object"),
            )
        })?;
        for op in a.keys() {
            if !matches!(op.as_str(), "equals" | "contains" | "notEquals" | "exists") {
                return Err(BridgeError::new(
                    ErrorCode::InvalidArgument,
                    format!("step {index}: unsupported assertion operator '{op}'"),
                ));
            }
        }
    }
    if let Some(kind) = obj.get("step").and_then(|v| v.as_str())
        && !matches!(kind, "over" | "into" | "out" | "continue")
    {
        return Err(BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("step {index}: unknown step kind '{kind}'"),
        ));
    }
    Ok(())
}
