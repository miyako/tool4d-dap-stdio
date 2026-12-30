# Security

## Local-first

- The daemon binds a **Unix domain socket** (mode `0600`) on macOS/Linux,
  or a loopback-only TCP port on other platforms. It is never exposed on a
  public interface.
- Remote debugger hosts require `security.allow_remote_hosts = true`.
- The optional HTTP/SSE service (`serve --http`) binds loopback only by
  default; non-loopback binds require `security.allow_remote_hosts` and
  it never proxies the raw 4D endpoint.

## Authentication

Local IPC clients authenticate with a per-daemon random token stored in
`daemon.json` with owner-only permissions, in addition to OS-level socket
permissions (DESIGN.md §13A.1).

## Permission profiles

| Profile | Operations |
|---|---|
| `read-only` | status, capabilities, events, inspection when stopped |
| `inspect` | + stack/scopes/variables, gated evaluation |
| `debug` | + breakpoints and execution control |
| `full-control` | + process launch |

The effective profile is the intersection of server policy and request; a
client cannot self-elevate. Enforced **daemon-side** on every IPC call
(`PERMISSION_DENIED`), with `security.allow_evaluate` and
`security.allow_process_launch` mirrored as server-side gates.

## Audit trail

The daemon appends one JSON line per RPC to `<state dir>/audit.jsonl`
(disable with `[audit] enabled = false`): timestamp, caller identity
(`cli`/`mcp`/`proxy`), method, session id, outcome, and error code.
Request parameters — including evaluated expressions and variable values —
are never recorded (DESIGN.md §15.6).

## Data minimization

- Event history and process output tails are bounded.
- Variable values are returned as DAP text and are never persisted.
- Ephemeral DAP references are scoped to a stop; the session reports
  `SESSION_NOT_STOPPED` rather than forwarding stale handles where
  detectable.
- `disconnect` never terminates the debuggee (`terminateDebuggee: false`).

## Ownership

The bridge refuses to operate when another debugger owns the session
(`DEBUGGER_OWNERSHIP_CONFLICT`) and never attempts to steal an IDE
session. Where ownership cannot be determined it reports `UNKNOWN` rather
than guessing.
