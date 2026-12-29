# Agent Integration

`4d-debugger` is designed so a coding agent never needs raw DAP knowledge.
Two equivalent interfaces exist: the CLI (shell workflows) and the MCP
server (agent tool calls). Both delegate to the same daemon-owned session.

## Recommended investigation workflow

1. `4d-debugger doctor` — check installations, daemon, endpoint.
2. `4d-debugger attach --port <p>` or `launch --executable <tool4d> --dap`.
3. `4d-debugger capabilities` — report only what the adapter negotiated.
4. `breakpoints set --file F --line N`.
5. Trigger the scenario externally, then `wait --event stopped` or
   `execution continue --wait`.
6. `inspect stack`, `inspect scopes --frame`, `inspect variables
   --reference`, `inspect evaluate --expression` (may execute code — see
   policy).
7. `snapshot` for a composite record.
8. `execution step-over|step-into|step-out` or `continue` only when the
   workflow authorizes resuming.
9. `disconnect` — never terminates the debuggee.

## Interpreting results

- JSON mode envelope: `{schemaVersion, ok, command, sessionId, data, error}`.
- `error.code` is a stable machine code; `error.retryable` is set only when
  meaningful.
- Exit codes 0–13 map to failure classes (see DESIGN.md §10.2).
- `SESSION_NOT_STOPPED` means the debuggee is running; wait for `stopped`.
- `CAPABILITY_UNSUPPORTED` means the adapter did not negotiate the feature.

## MCP usage

Point the agent at `4d-debugger mcp`. Tools return structured content;
prompts (`debug-investigate-exception`, etc.) encode safe investigation
order. See docs/MCP.md.

## Scenario usage (CI / regression)

`scenario validate` checks a file without connecting; `scenario run`
executes waits, snapshots, evaluations with assertions, and steps with
explicit timeouts. Assertions stop the run without implicitly resuming
execution.
