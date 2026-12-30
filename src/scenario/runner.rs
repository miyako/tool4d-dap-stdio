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
}

#[derive(Debug, Serialize)]
pub struct ScenarioResult {
    pub schema_version: u32,
    pub ok: bool,
    pub steps: Vec<StepResult>,
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// Execute a scenario against the daemon. Deterministic step ordering,
/// explicit timeouts, stop on first failed assertion (§9B).
pub async fn run_scenario(scenario: &Scenario, client: &DaemonClient) -> Result<ScenarioResult> {
    let mut results = Vec::new();
    let mut session_id: Option<String> = None;
    let mut failure: Option<String> = None;

    // Optional target setup: launch or attach before steps.
    if let Some(target) = &scenario.file.target {
        // `project` selects the real 4D flow: spawn
        // `<executable> --project <p> --dap` and attach to the
        // Content-Length DAP listener (same as `launch --transport tcp`).
        if let Some(project) = &target.project {
            let Some(exe) = &target.executable else {
                failure =
                    Some("target.project requires target.executable (the 4D Server binary)".into());
                results.push(StepResult {
                    index: 0,
                    action: "launch".into(),
                    ok: false,
                    detail: None,
                    error: failure.clone(),
                });
                return Ok(ScenarioResult {
                    schema_version: 1,
                    ok: false,
                    steps: results,
                    session_id,
                    failure,
                });
            };
            match client
                .call(
                    "session.launch",
                    json!({
                        "executable": exe,
                        "project": project,
                        "args": [],
                        "transport": "tcp",
                        "timeoutMs": 60000,
                    }),
                )
                .await
            {
                Ok(status) => {
                    session_id = status
                        .get("session_id")
                        .or_else(|| status.get("sessionId"))
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    results.push(StepResult {
                        index: 0,
                        action: "launch".into(),
                        ok: true,
                        detail: Some(status),
                        error: None,
                    });
                }
                Err(e) => {
                    failure = Some(format!("launch failed: {}", e.message));
                    results.push(StepResult {
                        index: 0,
                        action: "launch".into(),
                        ok: false,
                        detail: None,
                        error: Some(e.message),
                    });
                    return Ok(ScenarioResult {
                        schema_version: 1,
                        ok: false,
                        steps: results,
                        session_id,
                        failure,
                    });
                }
            }
        } else if let Some(exe) = &target.executable {
            match client
                .call(
                    "session.launch_stdio",
                    json!({
                        "executable": exe,
                        "args": [],
                        "dap": true,
                        "timeoutMs": 15000,
                    }),
                )
                .await
            {
                Ok(status) => {
                    session_id = status
                        .get("session_id")
                        .or_else(|| status.get("sessionId"))
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    results.push(StepResult {
                        index: 0,
                        action: "launch".into(),
                        ok: true,
                        detail: Some(status),
                        error: None,
                    });
                }
                Err(e) => {
                    failure = Some(format!("launch failed: {}", e.message));
                    results.push(StepResult {
                        index: 0,
                        action: "launch".into(),
                        ok: false,
                        detail: None,
                        error: Some(e.message),
                    });
                    return Ok(ScenarioResult {
                        schema_version: 1,
                        ok: false,
                        steps: results,
                        session_id,
                        failure,
                    });
                }
            }
        } else if let Some(att) = &target.attach {
            // The real 4D adapter speaks Content-Length DAP over TCP.
            let mut params = json!({ "transport": "tcp" });
            if let Some(h) = &att.host {
                params["host"] = json!(h);
            }
            params["port"] = json!(att.port.unwrap_or(19815));
            match client.call("session.attach", params).await {
                Ok(status) => {
                    session_id = status
                        .get("session_id")
                        .or_else(|| status.get("sessionId"))
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    results.push(StepResult {
                        index: 0,
                        action: "attach".into(),
                        ok: true,
                        detail: Some(status),
                        error: None,
                    });
                }
                Err(e) => {
                    failure = Some(format!("attach failed: {}", e.message));
                    results.push(StepResult {
                        index: 0,
                        action: "attach".into(),
                        ok: false,
                        detail: None,
                        error: Some(e.message),
                    });
                    return Ok(ScenarioResult {
                        schema_version: 1,
                        ok: false,
                        steps: results,
                        session_id,
                        failure,
                    });
                }
            }
        }
    }

    // Initial breakpoints.
    for bp in &scenario.file.breakpoints {
        let params = json!({
            "sessionId": session_id,
            "source": bp.file,
            "breakpoints": [{
                "line": bp.line,
                "condition": bp.condition,
                "hitCondition": bp.hit_condition,
            }],
        });
        match client.call("breakpoints.set", params).await {
            Ok(detail) => results.push(StepResult {
                index: results.len(),
                action: format!("breakpoint {}:{}", bp.file, bp.line),
                ok: true,
                detail: Some(detail),
                error: None,
            }),
            Err(e) => {
                failure = Some(format!("breakpoint setup failed: {}", e.message));
                results.push(StepResult {
                    index: results.len(),
                    action: format!("breakpoint {}:{}", bp.file, bp.line),
                    ok: false,
                    detail: None,
                    error: Some(e.message),
                });
                break;
            }
        }
    }

    // Steps.
    for (i, step) in scenario.file.steps.iter().enumerate() {
        if failure.is_some() {
            break;
        }
        let index = results.len();
        match run_step(client, session_id.as_deref(), step, i).await {
            Ok(detail) => {
                let action = describe_step(step);
                results.push(StepResult {
                    index,
                    action,
                    ok: true,
                    detail: Some(detail),
                    error: None,
                });
            }
            Err(e) => {
                let action = describe_step(step);
                failure = Some(format!("step {} failed: {}", i + 1, e.message));
                results.push(StepResult {
                    index,
                    action,
                    ok: false,
                    detail: None,
                    error: Some(e.message),
                });
                // Never continue implicitly after a failure (§9B).
                break;
            }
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
        ok: failure.is_none(),
        steps: results,
        session_id,
        failure,
    })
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
