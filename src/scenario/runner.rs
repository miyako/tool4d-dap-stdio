use serde::Serialize;
use serde_json::{Value, json};

use super::assertions;
use super::parser::Scenario;
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::daemon::ipc::DaemonClient;

/// Structured per-step result (§9B).
#[derive(Debug, Serialize)]
pub struct StepResult {
    pub index: usize,
    pub action: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
}

impl StepResult {
    fn new(index: usize, action: String, outcome: &Result<Value>) -> Self {
        let error = outcome.as_ref().err();
        Self {
            index,
            action,
            ok: error.is_none(),
            detail: match outcome {
                Ok(detail) => Some(detail.clone()),
                Err(e) => e.details.clone(),
            },
            error: error.map(|e| e.message.clone()),
            error_code: error.map(|e| e.code),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ScenarioResult {
    pub schema_version: u32,
    pub ok: bool,
    pub steps: Vec<StepResult>,
    pub session_id: Option<String>,
    /// Process the scenario started. It is left running, so the caller
    /// needs the id to stop it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// The error behind `failure`; the CLI reports it in the envelope.
    #[serde(skip)]
    pub error: Option<BridgeError>,
}

/// Execute a scenario against the daemon. Deterministic step ordering,
/// explicit timeouts, stop on first failed assertion (§9B).
pub async fn run_scenario(scenario: &Scenario, client: &DaemonClient) -> Result<ScenarioResult> {
    let mut results: Vec<StepResult> = Vec::new();
    let mut session_id: Option<String> = None;
    let mut pid: Option<u64> = None;
    let mut error: Option<BridgeError> = None;

    // Optional target setup: launch or attach before steps.
    if let Some((action, outcome)) = establish(scenario, client).await {
        results.push(StepResult::new(0, action.into(), &outcome));
        match outcome {
            Ok(status) => {
                session_id = status
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                pid = status.pointer("/target/pid").and_then(|v| v.as_u64());
            }
            Err(e) => error = Some(prefix_error(format!("{action} failed"), e)),
        }
    }

    // Initial breakpoints.
    for bp in &scenario.file.breakpoints {
        if error.is_some() {
            break;
        }
        let params = json!({
            "sessionId": session_id,
            "source": bp.file,
            "breakpoints": [{
                "line": bp.line,
                "condition": bp.condition,
                "hitCondition": bp.hit_condition,
            }],
        });
        let outcome = client.call("breakpoints.set", params).await;
        let action = format!("breakpoint {}:{}", bp.file, bp.line);
        results.push(StepResult::new(results.len(), action, &outcome));
        if let Err(e) = outcome {
            error = Some(prefix_error("breakpoint setup failed".into(), e));
        }
    }

    // Steps. Never continue implicitly after a failure (§9B).
    for (i, step) in scenario.file.steps.iter().enumerate() {
        if error.is_some() {
            break;
        }
        let outcome = run_step(client, session_id.as_deref(), step, i).await;
        results.push(StepResult::new(
            results.len(),
            describe_step(step),
            &outcome,
        ));
        if let Err(e) = outcome {
            error = Some(prefix_error(format!("step {} failed", i + 1), e));
        }
    }

    // Cleanup policy.
    match scenario.file.on_exit.as_deref().unwrap_or("keep-reserved") {
        "disconnect" => {
            if session_id.is_some() {
                let _ = client
                    .call("session.disconnect", json!({ "sessionId": session_id }))
                    .await;
            }
        }
        "terminate" => {
            // Only disconnect; process termination is never implied (§5.4).
            if session_id.is_some() {
                let _ = client
                    .call("session.disconnect", json!({ "sessionId": session_id }))
                    .await;
            }
        }
        _ => {}
    }

    Ok(ScenarioResult {
        schema_version: 1,
        ok: error.is_none(),
        steps: results,
        session_id,
        pid,
        failure: error.as_ref().map(|e| e.message.clone()),
        error,
    })
}

fn prefix_error(context: String, mut error: BridgeError) -> BridgeError {
    error.message = format!("{context}: {}", error.message);
    error
}

/// Launch or attach to the scenario's target. `None` when the scenario
/// names no target and uses the current session.
async fn establish(
    scenario: &Scenario,
    client: &DaemonClient,
) -> Option<(&'static str, Result<Value>)> {
    let target = scenario.file.target.as_ref()?;
    // `project` selects the real 4D flow: spawn
    // `<executable> --project <p> --dap` and attach to the Content-Length
    // DAP listener (same as `launch --transport tcp`).
    if let Some(project) = &target.project {
        let Some(exe) = &target.executable else {
            return Some((
                "launch",
                Err(BridgeError::new(
                    ErrorCode::InvalidArgument,
                    "target.project requires target.executable (the 4D Server binary)",
                )),
            ));
        };
        let params = json!({
            "executable": exe,
            "project": project,
            "args": [],
            "transport": "tcp",
            "timeoutMs": 60000,
        });
        return Some(("launch", client.call("session.launch", params).await));
    }
    if let Some(exe) = &target.executable {
        let params = json!({
            "executable": exe,
            "args": [],
            "dap": true,
            "timeoutMs": 15000,
        });
        return Some(("launch", client.call("session.launch_stdio", params).await));
    }
    let att = target.attach.as_ref()?;
    // The real 4D adapter speaks Content-Length DAP over TCP.
    let mut params = json!({ "transport": "tcp", "port": att.port.unwrap_or(19815) });
    if let Some(h) = &att.host {
        params["host"] = json!(h);
    }
    Some(("attach", client.call("session.attach", params).await))
}

fn describe_step(step: &Value) -> String {
    let obj = step.as_object().cloned().unwrap_or_default();
    if let Some(w) = obj.get("wait").and_then(|v| v.as_str()) {
        return format!("wait:{w}");
    }
    if obj.get("snapshot").and_then(|v| v.as_bool()) == Some(true) {
        return "snapshot".into();
    }
    if let Some(expr) = obj.get("evaluate").and_then(|v| v.as_str()) {
        return format!("evaluate:{expr}");
    }
    if let Some(kind) = obj.get("step").and_then(|v| v.as_str()) {
        return format!("step:{kind}");
    }
    if obj.get("continue").and_then(|v| v.as_bool()) == Some(true) {
        return "continue".into();
    }
    if obj.get("pause").and_then(|v| v.as_bool()) == Some(true) {
        return "pause".into();
    }
    "step".into()
}

async fn run_step(
    client: &DaemonClient,
    session_id: Option<&str>,
    step: &Value,
    _index: usize,
) -> Result<Value> {
    let obj = step
        .as_object()
        .ok_or_else(|| BridgeError::new(ErrorCode::InvalidArgument, "step must be an object"))?;
    let timeout_ms = obj
        .get("timeoutMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(30_000);

    if let Some(wait) = obj.get("wait").and_then(|v| v.as_str()) {
        let kind = if wait == "any" { None } else { Some(wait) };
        let result = client
            .call(
                "events.wait",
                json!({
                    "sessionId": session_id,
                    "kind": kind,
                    "timeoutMs": timeout_ms,
                }),
            )
            .await?;
        return Ok(result);
    }

    if obj.get("waitFor").and_then(|v| v.as_str()).is_some() {
        let kind = obj.get("waitFor").and_then(|v| v.as_str());
        return client
            .call(
                "events.wait",
                json!({
                    "sessionId": session_id,
                    "kind": kind,
                    "timeoutMs": timeout_ms,
                }),
            )
            .await;
    }

    if obj.get("snapshot").and_then(|v| v.as_bool()) == Some(true) {
        return client
            .call("snapshot.get", json!({ "sessionId": session_id }))
            .await;
    }

    if let Some(expr) = obj.get("evaluate").and_then(|v| v.as_str()) {
        let result = client
            .call(
                "inspect.evaluate",
                json!({ "sessionId": session_id, "expression": expr }),
            )
            .await?;
        if let Some(assert_obj) = obj.get("assert").and_then(|v| v.as_object()) {
            let actual = result
                .get("result")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            assertions::check(assert_obj, &actual).map_err(|msg| {
                BridgeError::new(ErrorCode::EvaluationFailed, msg)
                    .details(json!({ "actual": actual }))
            })?;
        }
        return Ok(result);
    }

    if let Some(kind) = obj.get("step").and_then(|v| v.as_str()) {
        let method = match kind {
            "over" => "execution.stepOver",
            "into" => "execution.stepInto",
            "out" => "execution.stepOut",
            "continue" => "execution.continue",
            other => {
                return Err(BridgeError::new(
                    ErrorCode::InvalidArgument,
                    format!("unknown step kind '{other}'"),
                ));
            }
        };
        let wait = obj
            .get("waitForStop")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut params = json!({ "sessionId": session_id });
        if wait {
            params["waitForStop"] = json!(true);
            params["timeoutMs"] = json!(timeout_ms);
        }
        return client.call(method, params).await;
    }

    if obj.get("continue").and_then(|v| v.as_bool()) == Some(true) {
        return client
            .call("execution.continue", json!({ "sessionId": session_id }))
            .await;
    }
    if obj.get("pause").and_then(|v| v.as_bool()) == Some(true) {
        return client
            .call("execution.pause", json!({ "sessionId": session_id }))
            .await;
    }

    Err(BridgeError::new(
        ErrorCode::InvalidArgument,
        "step has no recognized action",
    ))
}

/// Convenience: parse + validate without executing (dry run).
pub fn validate_text(text: &str) -> Result<()> {
    Scenario::parse(text).map(|_| ())
}
