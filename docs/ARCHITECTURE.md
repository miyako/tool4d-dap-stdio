# Architecture

`4d-debugger` follows the layered design in DESIGN.md §7. The daemon is the
authoritative owner of interactive sessions; CLI and MCP are clients of the
same core over a versioned local IPC protocol.

```text
CLI / MCP / scenario runner
        │  NDJSON over Unix socket (or loopback TCP on Windows)
        ▼
   4d-debuggerd  (daemon::server + daemon::rpc)
        │  SessionManager → DebugSession
        ▼
   dap::client  (sequence numbers, pending-request correlation,
                 per-request timeouts, event forwarding)
        │  Transport trait
        ▼
   transport::  Content-Length TCP | TCP-lines | WebSocket | stdio pipes
        │  EnvelopeMode: raw | dap-field | auto
        ▼
   4D / 4D Server / tool4d  (DAP endpoint — TCP + Content-Length framing,
                             verified live against 4D Server 21.2; see
                             docs/4D-DAP-TRANSPORT.md)
```

## Module map

| Module | Responsibility |
|---|---|
| `dap/` | DAP message model, client loop, request correlation, event stream |
| `transport/` | `Transport` trait + WebSocket, TCP-lines, and stdio adapters; envelope encode/decode |
| `core/` | `DebugSession`, lifecycle state machine, `EventBroker` (bounded history + cursors), `SessionManager`, error taxonomy/exit codes, capabilities |
| `process/` | Launch specs, captured-process spawning, stdout readiness scanning, executable discovery |
| `daemon/` | IPC endpoint (Unix socket / TCP fallback), identity file + token auth, NDJSON RPC dispatch |
| `cli/` | clap command tree, stable JSON output envelope, exit codes |
| `diagnostics/` | `doctor` environment/target report |
| `scenario/` | Versioned scenario schema, validation, deterministic runner |
| `mcp/` | Stdio MCP server (JSON-RPC) delegating to the daemon |
| `config/` | TOML + env config with precedence and validation |

## Key invariants

- **One controller per session.** Execution-control requests are issued
  through the single daemon-owned DAP connection.
- **Events are first-class.** `continue` returns when the request is
  accepted; stops arrive via the event broker. `wait`/`waitForStop` block on
  broker cursors, never on request completion.
- **Bounded state.** Event history, process output tails, and frame sizes
  are all capped.
- **No silent takeover.** Ownership conflicts surface as
  `DEBUGGER_OWNERSHIP_CONFLICT`; the bridge never steals an IDE session.
- **Disconnect ≠ terminate.** `disconnect` sends DAP `disconnect` with
  `terminateDebuggee: false` by default.
