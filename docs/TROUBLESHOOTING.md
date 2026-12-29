# Troubleshooting

## `DAEMON_UNAVAILABLE`

The CLI auto-starts the daemon on demand. If this persists:

- Check `4d-debugger daemon status`.
- Remove a stale identity file: `rm ~/Library/Application Support/4d-debugger/daemon.json` (macOS) — stale records are auto-detected by PID, but manual cleanup is safe.
- Set `FOURD_DEBUGGER_STATE_DIR` to a writable directory if the default is unavailable.

## `SESSION_NOT_FOUND`

No session exists or `--session` names a dead one. Sessions live in the
daemon's memory only; restarting the daemon loses them (by design — there
is no silent reconnect claiming state survived).

## `SESSION_NOT_STOPPED`

Stack/scopes/variables/evaluate require a stopped debuggee. Use
`execution continue --wait` or `wait --event stopped` first.

## Connection errors to the 4D endpoint

- Verify the transport: try `--transport websocket`, `tcp`, or `stdio`.
- The port relationship between the 4D server port and the debugger port
  is **not yet verified** — pass `--port` explicitly once known.
- Run `4d-debugger doctor` for endpoint reachability (TCP connect only
  proves a listener, not DAP).

## Process launch failures (`PROCESS_START_FAILED`, exit 11)

- Confirm `--executable` exists and is executable (`doctor` lists
  candidates).
- For `launch`, only the `stdio` transport is currently supported.
- Startup diagnostics (stdout/stderr tails) are captured by the process
  supervisor; check `--log-level debug` output.

## Timeouts (`DAP_REQUEST_TIMEOUT`, exit 8)

Increase `-t/--timeout` or the per-command `--timeout`. A timeout means the
adapter did not respond; it does not imply the debuggee stopped.

## MCP server not responding

Ensure `4d-debugger mcp` is invoked with no extra args; it speaks
newline-delimited JSON-RPC on stdio. Check that the daemon can start
(`daemon status`) since all tools delegate to it.
