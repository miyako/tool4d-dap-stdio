# MCP Server

`4d-debugger mcp` runs an MCP server on **stdio** (newline-delimited
JSON-RPC 2.0). It delegates every session operation to the local daemon, so
an MCP client and the CLI operate on the same authoritative session.

## Tools

| Tool | Daemon RPC |
|---|---|
| `debug_attach` | `session.attach` |
| `debug_launch` | `session.launch` (`transport:"tcp"`, the real 4D flow — requires `project`) or `session.launch_stdio` (`transport:"stdio"`) |
| `debug_disconnect` | `session.disconnect` |
| `debug_status` / `debug_capabilities` | `session.status` / `session.capabilities` |
| `debug_set_breakpoints` / `debug_list_breakpoints` / `debug_clear_breakpoints` | `breakpoints.*` |
| `debug_continue` / `debug_pause` / `debug_step_over` / `debug_step_into` / `debug_step_out` | `execution.*` |
| `debug_wait_for_stop` | `execution.waitForStop` |
| `debug_get_threads` / `debug_get_stack_trace` / `debug_get_scopes` / `debug_get_variables` / `debug_evaluate` | `inspect.*` |
| `debug_snapshot` | `snapshot.get` |
| `debug_get_events` / `debug_wait_for_event` | `events.*` |
| `debug_doctor` | local diagnostics |

Tool results return `structuredContent` (the raw daemon result) plus a
text rendering. Errors are reported with `isError: true` and the stable
error code in the text.

## Resources

`4d-debugger://session`, `.../state`, `.../capabilities`,
`.../breakpoints`, `.../events` — read-only views of daemon state.

## Prompts

`debug-investigate-exception`, `debug-investigate-breakpoint`,
`debug-analyze-call-stack`, `debug-investigate-variable` — reusable
investigation workflows that instruct the agent to gather evidence before
proposing changes and not to resume execution without authorization.

## Client configuration example

```json
{
  "mcpServers": {
    "4d-debugger": {
      "command": "4d-debugger",
      "args": ["mcp"]
    }
  }
}
```
