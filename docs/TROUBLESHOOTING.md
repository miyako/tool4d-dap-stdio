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

- The confirmed transport is `tcp`: Content-Length-framed DAP on port
  `19815` (or `publication_port + 2` from the project's
  `settings.4DSettings`). `--transport websocket`/`stdio` remain for
  hypothetical or third-party adapters only.
- Pass `--port` explicitly when the listener is not on the derived port.
- Run `4d-debugger doctor` for endpoint reachability (TCP connect only
  proves a listener, not DAP).

## Breakpoints stop on the wrong line in `.4dm` files

The 4D adapter's method line table reserves up to two header lines that
may be absent from the source file, so a breakpoint requested at file
line N can bind ~2 lines early (or never, near the top of the file).
The bridge auto-compensates: it inspects the first two lines of each
`.4dm` source and shifts the requested line by 0–2 (`//%attributes` on
line 1 → 0, `#DECLARE` in the first two lines → 1, otherwise → 2).
If your methods use a different header convention and stops still land
on the wrong line, the compensation may need extending — capture the
requested vs. actual line and file an issue.

## `PROCESS_START_FAILED` / launch failures (exit 11)

- Confirm `--executable` exists and is executable (`doctor` lists
  candidates).
- For a real 4D project use `launch --transport tcp --project
  <path.4DProject>` (spawns `<server> --project <p> --dap`); `stdio`
  launch is only for adapters that speak DAP on their own pipes.
- Startup diagnostics (stdout/stderr tails, including the `DAP_READY`
  marker wait) are captured by the process supervisor; check
  `--log-level debug` output.

## Timeouts (`DAP_REQUEST_TIMEOUT`, exit 8)

Increase `-t/--timeout` or the per-command `--timeout`. A timeout means the
adapter did not respond; it does not imply the debuggee stopped.

## MCP server not responding

Ensure `4d-debugger mcp` is invoked with no extra args; it speaks
newline-delimited JSON-RPC on stdio. Check that the daemon can start
(`daemon status`) since all tools delegate to it.
