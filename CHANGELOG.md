# Changelog

## 0.1.0 — 2026-12-30

Initial implementation of the DESIGN.md v0.2 architecture:

- DAP protocol layer: message model, client loop with sequence
  allocation, request/response correlation, per-request timeouts,
  asynchronous event stream.
- Transport adapters: WebSocket (tokio-tungstenite), TCP JSON-lines, and
  stdio pipes, with `raw`/`dap-field`/`auto` envelope modes covering the
  unverified Phase-0 hypotheses.
- Core: session lifecycle state machine, stop generations, bounded event
  broker with cursors, capability recording, per-source breakpoint state,
  session manager.
- Daemon: Unix-socket (TCP fallback) NDJSON IPC, protocol versioning,
  identity file with PID-liveness check and capability token, auto-start.
- CLI: full command tree (attach, launch, breakpoints, execution, inspect,
  events, wait, snapshot, doctor, daemon, scenario, mcp, serve), stable
  JSON envelope, documented exit codes.
- Diagnostics: `doctor` with executable discovery, daemon status, endpoint
  reachability.
- Scenario mode: versioned schema validation and deterministic runner
  with assertions.
- MCP: stdio JSON-RPC server with typed tools, resources, and prompts,
  delegating to the daemon.
- Config: TOML + env layering, security policy gates.

Not yet implemented / unverified: real 4D transport (Phase 0), WebSocket
launch readiness, HTTP/SSE service, source mappings enforcement,
permission profiles beyond the config gates.

## Unreleased

- Optional local DAP proxy (`4d-debugger proxy --listen ...`): standard
  Content-Length-framed DAP over loopback TCP, forwarding supported
  commands to the daemon and streaming events back as DAP events.
