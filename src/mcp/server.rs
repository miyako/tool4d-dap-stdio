use serde_json::{Value, json};

use super::tools;
use crate::daemon::ipc::DaemonClient;

/// Run the MCP server on stdio (newline-delimited JSON-RPC 2.0).
/// Delegates all session operations to the daemon so CLI and MCP share one
/// authoritative session (DESIGN.md §11, §13A).
pub async fn run_mcp_stdio() -> crate::core::errors::Result<()> {
    let client = DaemonClient::connect_or_start_as("mcp").await?;
    let stdin = tokio::io::stdin();
    let mut reader = tokio::io::BufReader::new(stdin);
    let stdout = tokio::io::stdout();
    let mut writer = tokio::io::BufWriter::new(stdout);
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.map_err(|e| {
            crate::core::errors::BridgeError::new(
                crate::core::errors::ErrorCode::Internal,
                e.to_string(),
            )
        })?;
        if n == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue, // not JSON-RPC; ignore
        };
        if let Some(response) = handle_message(&client, &request).await {
            let text = serde_json::to_string(&response).unwrap_or_default();
            writer.write_all(text.as_bytes()).await.map_err(|e| {
                crate::core::errors::BridgeError::new(
                    crate::core::errors::ErrorCode::Internal,
                    e.to_string(),
                )
            })?;
            writer.write_all(b"\n").await.map_err(|e| {
                crate::core::errors::BridgeError::new(
                    crate::core::errors::ErrorCode::Internal,
                    e.to_string(),
                )
            })?;
            writer.flush().await.map_err(|e| {
                crate::core::errors::BridgeError::new(
                    crate::core::errors::ErrorCode::Internal,
                    e.to_string(),
                )
            })?;
        }
    }
}

async fn handle_message(client: &DaemonClient, request: &Value) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request.get("method").and_then(|v| v.as_str())?;
    let params = request.get("params").cloned().unwrap_or(Value::Null);

    // Notifications have no id and expect no response.
    let is_notification = id.is_none();

    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-03-26")),
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false },
                "prompts": { "listChanged": false }
            },
            "serverInfo": { "name": "4d-debugger", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "notifications/initialized" | "notifications/cancelled" => return None,
        "tools/list" => Ok(json!({ "tools": tools::tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            if name == "debug_doctor" {
                // Doctor runs locally, not through the daemon.
                let exe = args.get("executable").and_then(|v| v.as_str());
                match crate::diagnostics::doctor::run_doctor(&crate::config::Config::default(), exe)
                    .await
                {
                    Ok(report) => Ok(json!(report)),
                    Err(e) => Err(e.message),
                }
            } else {
                match tools::dispatch_tool(client, name, &args).await {
                    Ok(data) => Ok(json!({
                        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&data).unwrap_or_default() }],
                        "structuredContent": data,
                        "isError": false
                    })),
                    Err(msg) => Ok(json!({
                        "content": [{ "type": "text", "text": msg }],
                        "isError": true
                    })),
                }
            }
        }
        "resources/list" => Ok(json!({ "resources": resource_definitions() })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            read_resource(client, uri).await
        }
        "prompts/list" => Ok(json!({ "prompts": prompt_definitions() })),
        "prompts/get" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            get_prompt(name)
        }
        _ => Err(format!("method not found: {method}")),
    };

    if is_notification {
        return None;
    }
    Some(match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(message) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": message }
        }),
    })
}

fn resource_definitions() -> Value {
    json!([
        { "uri": "4d-debugger://session", "name": "session", "description": "Current session summary" },
        { "uri": "4d-debugger://state", "name": "state", "description": "Current execution state" },
        { "uri": "4d-debugger://capabilities", "name": "capabilities", "description": "Negotiated capabilities" },
        { "uri": "4d-debugger://breakpoints", "name": "breakpoints", "description": "Breakpoint list" },
        { "uri": "4d-debugger://events", "name": "events", "description": "Recent event history" },
    ])
}

async fn read_resource(client: &DaemonClient, uri: &str) -> Result<Value, String> {
    let method = match uri {
        "4d-debugger://session" | "4d-debugger://state" => "session.status",
        "4d-debugger://capabilities" => "session.capabilities",
        "4d-debugger://breakpoints" => "breakpoints.list",
        "4d-debugger://events" => "events.list",
        _ => return Err(format!("unknown resource '{uri}'")),
    };
    let params = if uri == "4d-debugger://events" {
        json!({ "after": 0, "limit": 100 })
    } else {
        json!({})
    };
    client
        .call(method, params)
        .await
        .map(|data| {
            json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&data).unwrap_or_default()
                }]
            })
        })
        .map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
}

fn prompt_definitions() -> Value {
    json!([
        {
            "name": "debug-investigate-exception",
            "description": "Investigate a stopped exception: gather stack, scopes, variables before proposing fixes.",
            "arguments": []
        },
        {
            "name": "debug-investigate-breakpoint",
            "description": "Inspect state at the current breakpoint stop.",
            "arguments": []
        },
        {
            "name": "debug-analyze-call-stack",
            "description": "Walk the call stack and identify the failing frame.",
            "arguments": []
        },
        {
            "name": "debug-investigate-variable",
            "description": "Evaluate a targeted expression at the current stop.",
            "arguments": [
                { "name": "expression", "description": "4D expression to evaluate", "required": true }
            ]
        },
    ])
}

fn get_prompt(name: &str) -> Result<Value, String> {
    let text = match name {
        "debug-investigate-exception" => {
            "A 4D debug session has stopped on an exception. Use debug_get_stack_trace, debug_get_scopes and debug_get_variables to gather evidence. Distinguish observed values from hypotheses. Do not resume execution (debug_continue/step_*) until the user authorizes it."
        }
        "debug-investigate-breakpoint" => {
            "The debuggee stopped at a breakpoint. Inspect the current frame's scopes and variables with debug_get_scopes/debug_get_variables, then debug_snapshot for a composite view. Do not modify source or resume execution without authorization."
        }
        "debug-analyze-call-stack" => {
            "Retrieve the stack trace with debug_get_stack_trace, identify the innermost relevant frame, then inspect its scopes and variables. Report observed facts separately from hypotheses."
        }
        "debug-investigate-variable" => {
            "Evaluate the requested expression with debug_evaluate at the current stop. Evaluation may execute code; report the result verbatim including type and any error."
        }
        other => return Err(format!("unknown prompt '{other}'")),
    };
    Ok(json!({
        "description": name,
        "messages": [{
            "role": "user",
            "content": { "type": "text", "text": text }
        }]
    }))
}
