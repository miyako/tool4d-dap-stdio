# Changelog

## Unreleased

Fixes for issues #8–#14, checked against 4D Server 21.2:

- **#8 State after stepping**: 4D sends the next `stopped` event before
  the reply to the step or continue request, and the reply then marked the
  session running. It is now marked running before the request is sent, so
  `inspect` works after every step.
- **#9 `#DECLARE` line offset**: breakpoints stopped one line early in
  methods starting with `#DECLARE`. The offset is now 0 with
  `//%attributes` on line 1 (also after a byte order mark), otherwise 2.
- **#10 `continue` without a thread**: resumes the stopped thread instead
  of sending no thread, which made 4D ignore later breakpoints. With no
  stopped thread, continue and step fail with `SESSION_NOT_STOPPED`.
- **#11 Late `wait`**: waiting for `stopped` without a cursor returns the
  current stop at once if the session is already stopped.
- **#12 Launch**: `publication_port` is found anywhere in the settings
  file. A failed launch stops the process it started. A process that exits
  early is reported at once (`PROCESS_EXITED`, with its stderr). A
  handshake refused during startup is retried. The process id is in
  `target.pid`.
- **#13 Scenario result**: a failed step gives `ok: false`, an error code
  and a non-zero exit code; step results stay in `data`, with the server's
  process id in `data.pid`.
- **Windows, captured output**: the first command starts the daemon, which
  kept the caller's output pipe open, so a script capturing the output
  waited forever. The daemon no longer inherits it.
- **#14 Warnings**: results carry `warnings` when 4D keeps class-file
  breakpoints that were removed, and when an `evaluate` result may hide an
  error. See "Known 4D limits" in `docs/DAP-COMPATIBILITY.md`.

Fixes for issues #2–#7 reported against 0.2.0:

- **#2 Breakpoint line offset**: the 4D adapter's method line table
  reserves up to two header lines absent from the source file, so
  breakpoints bound ~2 lines early (or never). The daemon now
  compensates per `.4dm` source — offset 0 when line 1 is
  `//%attributes`, 1 when `#DECLARE` appears in the first two lines,
  otherwise 2 (verified live on 4D Server 21.2). Compensation applies
  on the wire only; stored breakpoints stay in file-accurate lines.
- **#3 Stale wait cursor**: `events.list`, `events.wait`,
  `execution.waitForStop`, and `execution.* --wait` now default `after`
  to the session's latest event id at call time (captured *before* the
  resume request for `--wait`) instead of 0, which returned the
  session's first retained event.
- **#4 Status after continue**: the adapter never emits `continued`;
  a successful `continue`/step request now marks the session running
  immediately instead of leaving `stopped: true` until restart.
- **#5 Evaluate without frame**: while stopped, `inspect.evaluate`
  without `frameId` now defaults to the top stack frame of the stopped
  thread (clear error if no frame is available) instead of returning an
  empty result with `ok: true`.
- **#6 Scenario launch**: `target.project` now calls `session.launch`
  (spawn `<exe> --project <p> --dap` + TCP attach) like the CLI
  `launch --transport tcp` path instead of `session.launch_stdio` with
  empty args; `target.executable` alone keeps stdio launch; scenario
  attach defaults to `tcp` on port 19815.
- **#7 Stale transport docs/defaults**: MCP `debug_attach` schema and
  the daemon `session.attach` fallback now default to `tcp`
  (Content-Length DAP — the confirmed real transport); TROUBLESHOOTING
  updated (tcp launch flow, port derivation, breakpoint offset note).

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
