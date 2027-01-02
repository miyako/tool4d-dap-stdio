use serde_json::{Value, json};

/// MCP tool definitions (DESIGN.md §11.2). Schemas are hand-written but
/// mirror the daemon RPC params so CLI/MCP share one contract.
pub fn tool_definitions() -> Value {
    json!([
        tool(
            "debug_attach",
            "Attach to a running 4D debugger endpoint",
            json!({
                "type": "object",
                "properties": {
                    "host": { "type": "string", "default": "127.0.0.1" },
                    "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "serverPort": { "type": "integer" },
                    "transport": { "type": "string", "enum": ["tcp", "websocket", "tcp-lines", "stdio"], "default": "tcp" },
                    "envelope": { "type": "string", "enum": ["raw", "dap-field", "auto"] },
                    "timeoutMs": { "type": "integer", "minimum": 100, "default": 15000 }
                },
                "additionalProperties": true
            })
        ),
        tool(
            "debug_launch",
            "Launch a 4D target: 'tcp' spawns `<server> --project <p> --dap` and attaches to the Content-Length DAP listener (the real 4D flow); 'stdio' treats the executable itself as a DAP server",
            json!({
                "type": "object",
                "properties": {
                    "executable": { "type": "string" },
                    "project": { "type": "string", "description": "Path to .4DProject (required for transport=tcp)" },
                    "transport": { "type": "string", "enum": ["tcp", "stdio"], "default": "tcp" },
                    "args": { "type": "array", "items": { "type": "string" } },
                    "env": { "type": "object" },
                    "cwd": { "type": "string" },
                    "host": { "type": "string", "default": "127.0.0.1" },
                    "port": { "type": "integer" },
                    "envelope": { "type": "string", "enum": ["raw", "dap-field", "auto"] },
                    "dap": { "type": "boolean", "default": true },
                    "dapCommand": { "type": "string", "enum": ["attach", "launch"] },
                    "timeoutMs": { "type": "integer", "default": 60000 }
                },
                "required": ["executable"],
                "additionalProperties": false
            })
        ),
        tool(
            "debug_disconnect",
            "Disconnect the session without terminating the debuggee",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_status",
            "Session lifecycle, target, capabilities summary",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_capabilities",
            "Negotiated DAP capabilities",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_set_breakpoints",
            "Set source breakpoints (replaces the set for that source)",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "source": { "type": "string" },
                    "breakpoints": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "line": { "type": "integer", "minimum": 1 },
                                "condition": { "type": "string" },
                                "hitCondition": { "type": "string" },
                                "logMessage": { "type": "string" }
                            },
                            "required": ["line"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["source", "breakpoints"],
                "additionalProperties": false
            })
        ),
        tool(
            "debug_list_breakpoints",
            "List verified breakpoints",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_clear_breakpoints",
            "Clear breakpoints for a source or all sources",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "source": { "type": "string" }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_continue",
            "Continue the stopped thread (non-blocking unless waitForStop)",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "threadId": { "type": "integer" },
                    "waitForStop": { "type": "boolean", "default": false },
                    "timeoutMs": { "type": "integer", "default": 30000 }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_pause",
            "Pause execution",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "threadId": { "type": "integer" }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_step_over",
            "Step over on a thread",
            tool_args_thread()
        ),
        tool(
            "debug_step_into",
            "Step into on a thread",
            tool_args_thread()
        ),
        tool("debug_step_out", "Step out on a thread", tool_args_thread()),
        tool(
            "debug_wait_for_stop",
            "Wait for a stop. Returns the current stop at once if already stopped; pass `after` (an event id) to wait for a newer one",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "timeoutMs": { "type": "integer", "minimum": 1, "default": 30000 },
                    "after": { "type": "integer" }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_get_threads",
            "List debug threads",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_get_stack_trace",
            "Stack trace for a thread (defaults to stopped thread)",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "threadId": { "type": "integer" }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_get_scopes",
            "Scopes for a stack frame",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "frameId": { "type": "integer" }
                },
                "required": ["frameId"],
                "additionalProperties": false
            })
        ),
        tool(
            "debug_get_variables",
            "Variables for a variablesReference",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "variablesReference": { "type": "integer" },
                    "start": { "type": "integer" },
                    "count": { "type": "integer" }
                },
                "required": ["variablesReference"],
                "additionalProperties": false
            })
        ),
        tool(
            "debug_evaluate",
            "Evaluate an expression in the stopped debuggee (may execute code)",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "expression": { "type": "string" },
                    "frameId": { "type": "integer" },
                    "context": { "type": "string", "enum": ["watch", "repl", "hover"] }
                },
                "required": ["expression"],
                "additionalProperties": false
            })
        ),
        tool(
            "debug_snapshot",
            "Composite snapshot of current stopped execution",
            json!({
                "type": "object",
                "properties": { "sessionId": { "type": "string" } },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_get_events",
            "Recent debugger events after a cursor",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "after": { "type": "integer", "default": 0 },
                    "limit": { "type": "integer", "default": 100 }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_wait_for_event",
            "Wait for any debugger event",
            json!({
                "type": "object",
                "properties": {
                    "sessionId": { "type": "string" },
                    "kind": { "type": "string" },
                    "after": { "type": "integer", "description": "Event id to wait after; defaults to events from now on, except that kind `stopped` returns the current stop" },
                    "timeoutMs": { "type": "integer", "default": 30000 }
                },
                "additionalProperties": false
            })
        ),
        tool(
            "debug_doctor",
            "Environment and target diagnostics",
            json!({
                "type": "object",
                "properties": { "executable": { "type": "string" } },
                "additionalProperties": false
            })
        ),
    ])
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

fn tool_args_thread() -> Value {
    json!({
        "type": "object",
        "properties": {
            "sessionId": { "type": "string" },
            "threadId": { "type": "integer" },
            "waitForStop": { "type": "boolean", "default": false },
            "timeoutMs": { "type": "integer", "default": 30000 }
        },
        "additionalProperties": false
    })
}

/// Map an MCP tool name to the daemon RPC method and invoke it.
pub async fn dispatch_tool(
    client: &crate::daemon::ipc::DaemonClient,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let method = match name {
        "debug_attach" => "session.attach",
        "debug_launch" => {
            // TCP launch is the confirmed real-4D flow; stdio stays for
            // adapters that speak DAP on their own pipes.
            if args
                .get("transport")
                .and_then(|v| v.as_str())
                .map(|t| t == "stdio")
                .unwrap_or(false)
            {
                "session.launch_stdio"
            } else {
                "session.launch"
            }
        }
        "debug_disconnect" => "session.disconnect",
        "debug_status" => "session.status",
        "debug_capabilities" => "session.capabilities",
        "debug_set_breakpoints" => "breakpoints.set",
        "debug_list_breakpoints" => "breakpoints.list",
        "debug_clear_breakpoints" => "breakpoints.clear",
        "debug_continue" => "execution.continue",
        "debug_pause" => "execution.pause",
        "debug_step_over" => "execution.stepOver",
        "debug_step_into" => "execution.stepInto",
        "debug_step_out" => "execution.stepOut",
        "debug_wait_for_stop" => "execution.waitForStop",
        "debug_get_threads" => "inspect.threads",
        "debug_get_stack_trace" => "inspect.stack",
        "debug_get_scopes" => "inspect.scopes",
        "debug_get_variables" => "inspect.variables",
        "debug_evaluate" => "inspect.evaluate",
        "debug_snapshot" => "snapshot.get",
        "debug_get_events" => "events.list",
        "debug_wait_for_event" => "events.wait",
        "debug_doctor" => return Err("debug_doctor is handled locally".to_string()),
        other => return Err(format!("unknown tool '{other}'")),
    };

    // Translate camelCase args to the daemon's expected params where needed.
    let mut params = args.clone();
    if let Some(obj) = params.as_object_mut()
        && let Some(v) = obj.remove("variablesReference")
    {
        obj.insert("variablesReference".to_string(), v);
    }
    // debug_set_breakpoints uses `source`+`breakpoints` already matching RPC.

    client
        .call(method, params)
        .await
        .map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
}
