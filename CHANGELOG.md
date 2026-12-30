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

## 0.2.0 — 2026-12-30

- **Live verification (Phase 0b) against 4D Server 21.2**: launch →
  attach → `configurationDone` → verified breakpoints → threads →
  events all confirmed on the real wire. Fixed three bugs it exposed:
  DAP request arguments were serialized as `body` instead of
  `arguments`; `configurationDone` was never sent after the handshake;
  initialize capabilities were read from a nested key instead of the
  flat response body.
- Stopped-state live verification on 4D Server 21.2: breakpoint hits,
  `stackTrace`/`scopes`/`variables`/`evaluate`, `next`, `stepOut`
  (cross-method), stop-generation tracking, and `breakpoints remove`.
  Fixed: stored breakpoints now merge requested line/condition metadata
  because the adapter returns bare `{"verified": true}` entries.
- Source mappings (§16.2): `[[source_mappings]]` translate local↔remote
  paths at the daemon boundary — outbound breakpoint sources are mapped
  to remote paths, inbound breakpoint/stack-trace paths gain a
  `localPath` annotation.
- MCP `debug_launch` routes to `session.launch` (real TCP flow) by
  default; `transport:"stdio"` selects `session.launch_stdio`.
- Optional HTTP/SSE service (§14, Phase 6): `serve --http <addr>` or
  `[service] http_bind` exposes `/health`, `/sessions` CRUD,
  capabilities/breakpoints/inspect/execution endpoints, and an SSE event
  feed — all delegating to the same daemon RPC dispatch as CLI/MCP.
  Loopback-only unless `allow_remote_hosts`.
- Daemon-enforced permission profiles (§15.3): `[permissions] profile`
  config, `--profile` client request, `PERMISSION_DENIED` on violation,
  effective = min(server, client).
- Server-side security gates: `allow_evaluate` / `allow_process_launch`
  now enforced in daemon RPC dispatch, not just the CLI.
- Audit trail (§15.6): JSONL audit log (`<state dir>/audit.jsonl`,
  `[audit]` config) recording caller, method, session, outcome — never
  parameters. Caller identity plumbed through IPC (`cli`/`mcp`/`proxy`).
- Phase-0 static analysis of the official `4d-debugger` VS Code
  extension confirmed the real transport: TCP + standard DAP
  `Content-Length` framing, default port 19815
  (`publication_port + 2` from `settings.4DSettings`), launch via
  `<4D Server> --project <path> --dap` with a `DAP_READY` stdout marker,
  minimum 4D 20R8. See `docs/4D-DAP-TRANSPORT.md`.
- New `ContentLengthTransport` and `TcpTransport` (`tcp` =
  Content-Length, `tcp-lines` = JSON-lines fallback). `tcp` is now the
  default transport.
- New `session.launch` RPC + `launch` CLI path implementing the
  confirmed flow: spawn `--project <p> --dap`, wait for `DAP_READY`/port
  readiness, attach over TCP. `--transport stdio` keeps pipe-based
  launch; `--project` is required for TCP launch.
- Optional local DAP proxy (`4d-debugger proxy --listen ...`): standard
  Content-Length-framed DAP over loopback TCP, forwarding supported
  commands to the daemon and streaming events back as DAP events.
