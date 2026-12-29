# 4D Debugger — Developer Implementation Specification (v0.2)

**Project:** `4d-debugger`  
**Proposed repository:** `miyako/4d-debugger`  
**Executable:** `4d-debugger`  
**Status:** Revised draft implementation specification  
**Specification version:** 0.2.0  
**Target product version:** 1.0.0  
**Date:** 2026-12-29  
**Audience:** Developers implementing a cross-platform, agent-friendly bridge to the 4D Remote Debugger.

---

## 1. Executive summary

`4d-debugger` is a standalone debugging system that makes the 4D Remote Debugger accessible to coding agents and automation systems through predictable, structured interfaces.

Its architecture has one persistent session owner and several front ends:

1. **Local daemon** — the authoritative owner of interactive debugger sessions, process supervision, DAP connection, event history, and session state.
2. **CLI** — one-shot commands that communicate with the daemon over local IPC, plus standalone diagnostic and scenario-validation commands.
3. **MCP server** — typed, agent-oriented tools, resources, and prompts. It either owns a session directly in a simple single-process configuration or delegates to the daemon.
4. **Scenario runner** — reproducible, declarative debugging workflows with assertions and bounded snapshots.
5. **Optional DAP proxy** — a local DAP endpoint for clients that already speak DAP.
6. **Optional HTTP/SSE service interface** — a later interface to the same daemon-owned core, not a second debugger implementation.

The bridge must not reimplement the 4D runtime or debugger. The 4D debugger remains authoritative. `4d-debugger` is a DAP client plus a 4D-specific transport adapter, persistent daemon, session manager, event broker, scenario runner, and agent-friendly API.

The central design principle is:

> Agents should receive structured execution state and explicit debugger capabilities, not terminal-oriented debugger text or raw protocol traffic.

A mandatory first milestone is protocol reconnaissance against the official 4D VS Code debugger extension and a real 4D instance. The precise WebSocket endpoint, handshake, envelope, channel negotiation, and lifecycle semantics must be confirmed before the transport is treated as stable.

---

## 2. Goals and non-goals

### 2.1 Goals

- Connect to a 4D Remote Debugger endpoint using the transport actually implemented by 4D.
- Support launching `4D`, `4D Server`, or `tool4d` in DAP mode where supported by the installed version.
- Support attaching to an already-running eligible 4D process.
- Expose DAP operations through a stable, agent-oriented CLI and MCP API.
- Set, list, remove, and clear source breakpoints.
- Continue, pause, step over, step into, and step out.
- Inspect threads, stack frames, scopes, variables, and evaluate expressions where supported.
- Receive and preserve asynchronous debugger events.
- Report negotiated capabilities instead of assuming every DAP feature is implemented by every 4D version.
- Produce stable JSON output, predictable exit codes, useful diagnostics, and machine-readable errors.
- Enforce exclusive debugger ownership and avoid disrupting an existing IDE debugging session.
- Run on supported macOS, Windows, and Linux environments.
- Keep the core independent of any particular coding agent.
- Keep interactive sessions alive across separate CLI invocations through a persistent daemon.
- Provide a declarative scenario format for reproducible debugging and CI.
- Provide a composite execution snapshot that gathers the most useful current-stop evidence.
- Provide an optional local DAP proxy for existing DAP-native clients.
- Provide deterministic diagnostics and server discovery through `doctor`.

### 2.2 Non-goals

- Reimplementing the 4D runtime, compiler, interpreter, or debugger.
- Replacing the official 4D VS Code extension.
- Inventing debugger capabilities not advertised or demonstrated by the 4D DAP endpoint.
- Providing a general-purpose remote shell or arbitrary process-control service.
- Automatically modifying project source code to repair bugs.
- Promising transparent reconnect or restoration of a lost debugging state.
- Supporting simultaneous independent controllers for one debuggee in the first release.
- Treating a snapshot of inspected variables as a restorable runtime checkpoint.

### 2.3 Success criteria

A developer or agent can launch or attach to an eligible 4D process, set breakpoints, wait for a stop, inspect the call stack and variables, evaluate an expression, step execution, continue, and disconnect without requiring the VS Code UI.

---

## 3. Product shape and interfaces

The daemon is the authoritative owner of interactive sessions. CLI and MCP are clients of the same core. The optional DAP proxy is another front end, not a separate debugger implementation.

```text
Coding agents / developers
       |            |             |
      CLI          MCP        DAP-native IDE/agent
       |            |             |
       +------------+-------------+
                    |
              Local IPC/API
                    |
              4d-debuggerd
       - Session ownership
       - DAP receive loop
       - Event broker/history
       - Process supervision
       - Scenario orchestration
       - Policy and audit
                    |
              DAP client
                    |
        Verified 4D transport adapter
                    |
             4D / 4D Server
```

### 3.1 Local daemon — first-class component

The daemon (proposed executable name `4d-debuggerd`, or a `serve` subcommand if a separate binary is undesirable) owns:

- the live 4D transport connection;
- DAP request correlation and event receive loop;
- session lifecycle and stop-generation state;
- breakpoint state and negotiated capabilities;
- bounded event and process-output buffers;
- process supervision for targets launched by the bridge;
- scenario execution;
- controller/observer ownership and policy enforcement.

A daemon is required whenever an interactive session must survive across separate CLI invocations. It should start on demand when a command needs a persistent session, or be started explicitly with `4d-debugger serve`.

The daemon must expose a local IPC endpoint. Use Unix domain sockets on macOS/Linux and named pipes on Windows. The IPC protocol should be versioned, newline-delimited JSON (NDJSON) initially, with request IDs and structured errors. Do not expose the raw debugger endpoint through this IPC layer.

### 3.2 CLI

The CLI is suitable for one-shot commands and shell workflows. Interactive session commands communicate with the daemon. Pure diagnostics, schema validation, and scenario-file validation may run without an active daemon.

Support text output for humans and stable JSON output for agents. Stdout must remain machine-readable in JSON/JSONL modes; diagnostics go to stderr.

### 3.3 MCP

The MCP server exposes high-level tools, resources, and prompts. It should delegate to the daemon so that a CLI command and MCP call can operate on the same session. A direct embedded-core mode may be supported for simple local use, but it must not create a second controller when a daemon already owns the session.

### 3.4 Scenario runner

Scenario mode executes a declarative, versioned debugging workflow. It is designed for reproducibility, regression investigation, and CI. It must use the same session and operation APIs as the CLI and MCP.

### 3.5 Optional DAP proxy

A local DAP proxy is for clients that already speak DAP. It accepts a local DAP connection and forwards supported DAP messages to the daemon-owned 4D session. It is not required for 1.0 unless a concrete integration needs it.

### 3.6 Optional HTTP/SSE interface

A later service interface may expose authenticated local HTTP endpoints and SSE event subscriptions. It must call the same core operations as CLI and MCP. Do not implement a separate debugger engine for HTTP.

### 3.7 One-shot versus persistent operation

A one-shot command can connect, perform an independent operation, return a result, and disconnect. But a debugging session that must survive between commands requires a persistent owner.

Do not create a fresh debugger connection for every CLI command and imply that breakpoint, execution, or stop state will persist. If the daemon is unavailable, the CLI should either start it or return a clear daemon-unavailable error according to configuration.

---

## 4. Technical foundation and protocol boundaries

### 4.1 DAP

Use the Debug Adapter Protocol as the semantic model for debugger operations. Relevant requests include:

- `initialize`
- `attach` or `launch`
- `setBreakpoints`
- `setExceptionBreakpoints`
- `configurationDone`
- `threads`
- `stackTrace`
- `scopes`
- `variables`
- `evaluate`
- `continue`
- `pause`
- `next`
- `stepIn`
- `stepOut`
- `disconnect`

Relevant events include:

- `initialized`
- `stopped`
- `continued`
- `output`
- `breakpoint`
- `thread`
- `terminated`
- `exited`

The actual supported request and event set must be discovered through DAP capability negotiation and real integration tests.

### 4.2 Separate standard DAP from the 4D transport

Implement two independent layers:

1. **DAP protocol layer** — DAP request/response/event semantics, sequence numbers, pending requests, capabilities, and event dispatch.
2. **4D transport adapter** — WebSocket connection, 4D message envelope, `DAP` message type, `channelId`, readiness handling, and any 4D-specific framing.

Do not leak WebSocket envelope details into the CLI or MCP schemas.

### 4.3 Transport facts to verify

The following details are not safe to guess and must be established from the official extension and captured traffic:

- WebSocket URL, path, and endpoint discovery.
- Whether the debugger endpoint is derived from the application server port.
- WebSocket handshake requirements and any authentication.
- Exact JSON envelope around DAP messages.
- Exact location and type of the `DAP` discriminator.
- How `channelId` is allocated, negotiated, scoped, and retired.
- Whether multiple channels or sessions are possible.
- How DAP messages are correlated inside the envelope.
- How `DAP_READY` is emitted and whether it means transport-ready, DAP-ready, or merely process-started.
- How errors are represented when the database cannot open.
- How remote debugger ownership is detected.
- What happens when the remote client disconnects.
- Whether the local debugger remains disabled after a remote session ends.
- Whether the endpoint differs between 4D Server, 4D, and `tool4d`.
- Whether transport behavior changes between supported 4D releases.

### 4.4 Protocol reconnaissance deliverable

Before implementing the production transport, create `docs/4D-DAP-TRANSPORT.md` containing:

- captured connection and handshake sequence;
- sanitized example WebSocket frames;
- envelope schema and field types;
- channel lifecycle;
- readiness and failure behavior;
- request/response/event examples;
- observed authentication and ownership behavior;
- compatibility notes by 4D version;
- unresolved questions and test evidence.

The supplied Phase 0 archive is a useful starting point and should be reviewed and validated rather than rewritten automatically. Its components include a passive/session probe, fake DAP server, probe tests, capture checklist, transport findings template, and JSON contracts for CLI output, daemon RPC, MCP tools, scenarios, configuration, and transcripts.

Before relying on it:
- run its positive-control tests against the fake server;
- inspect the probe's framing and transport hypotheses;
- verify that its active mode cannot accidentally connect to a production server;
- confirm the transcript redaction procedure;
- adapt its schemas to the final v0.2 contract rather than treating them as immutable.

The Phase 0 checklist should test competing hypotheses separately: raw TCP DAP, raw JSON, WebSocket carrying DAP, WebSocket carrying a wrapped object, and WebSocket carrying a wrapped string. These are hypotheses, not claims about the actual 4D implementation. A passive probe must send no bytes. An active probe must require an explicit opt-in because initialization may claim the single debugger slot.

Use the official `4D-Debugger-VSCode` extension as the behavioral reference. The source repository may be inaccessible in some environments due to organization SSO; in that case, use a locally installed extension package, official documentation, and captured traffic. Do not claim source inspection if it was not possible.

---

## 5. Runtime launch and process supervision

### 5.1 Supported launch targets

The launcher should support:

- 4D desktop application;
- 4D Server;
- `tool4d`, when the installed build supports the required DAP mode.

The exact executable path and arguments are platform- and installation-specific. Accept an explicit executable path rather than hard-coding installation locations.

### 5.2 DAP mode

The 4D command-line help advertises a `--dap` option described as launching the Debugger Adapter Protocol server. The bridge should use this option only after verifying the behavior for the target 4D build.

The observed startup flow may include a `DAP_READY` marker on stdout, with diagnostic output on stdout/stderr. Treat this as a candidate readiness signal, not as a fully specified contract until verified.

### 5.3 Launch command model

Example:

```sh
4d-debugger launch \
  --executable "/Applications/4D/4D" \
  --project "/work/MyProject" \
  --dap \
  --wait-ready
```

The CLI should allow explicit executable arguments and environment variables. Avoid shell-string concatenation; pass arguments as an array to the process API.

### 5.4 Process ownership

Track whether the process was:

- `launched_by_bridge`;
- `attached_external`;
- `unknown`.

Default disconnect behavior must preserve the 4D process. A debugger detach is not equivalent to terminating the process.

A separate, explicitly requested process-termination command may be added later, with strong confirmation and policy checks. It must not be part of ordinary `disconnect`.

### 5.5 Startup failure

If the project/database cannot be opened, the launched process may exit before the DAP endpoint becomes ready. Capture:

- exit code;
- stdout and stderr tails;
- startup timeout;
- executable and sanitized argument metadata;
- whether a readiness marker was seen.

Do not return a generic connection error when the actual cause is a process startup failure.

---

## 6. Recommended implementation technology

### 6.1 Language

**Rust is the recommended implementation language.**

Reasons:

- native cross-platform executable distribution;
- strong asynchronous I/O and concurrency support;
- suitable WebSocket and process-supervision libraries;
- type-safe protocol models;
- straightforward static binary distribution;
- no required Python or Node runtime for the core executable.

### 6.2 Suggested dependencies

| Concern | Suggested crate |
|---|---|
| Async runtime | `tokio` |
| WebSocket | `tokio-tungstenite` |
| Serialization | `serde`, `serde_json` |
| CLI | `clap` |
| MCP | Rust MCP SDK / official compatible Rust implementation |
| JSON schema | `schemars` |
| Configuration | `toml`, `serde` |
| Logging | `tracing`, `tracing-subscriber` |
| HTTP service (optional) | `axum` |
| Process launch | `tokio::process` |
| Errors | `thiserror`, `anyhow` |
| Testing | `tokio::test`, `wiremock` or a local mock WebSocket server |

Pin dependency versions and verify the MCP SDK's current transport and protocol compatibility before implementation.

### 6.3 Runtime policy

The released CLI should not require users to install Python, Node.js, or a separate language runtime. Build native binaries for each supported target.

---

## 7. Internal architecture and module boundaries

The project should be structured so that protocol handling, session state, and user-facing interfaces can evolve independently.

```text
src/
  main.rs
  cli/
    mod.rs
    commands.rs
    output.rs
    validation.rs
  config/
    mod.rs
    load.rs
    schema.rs
  core/
    mod.rs
    session.rs
    session_manager.rs
    state.rs
    capabilities.rs
    events.rs
    errors.rs
    policy.rs
    ownership.rs
  dap/
    mod.rs
    client.rs
    message.rs
    request.rs
    response.rs
    event.rs
    capabilities.rs
    correlation.rs
  transport/
    mod.rs
    websocket.rs
    envelope.rs
    channel.rs
    discovery.rs
  process/
    mod.rs
    launcher.rs
    supervisor.rs
    readiness.rs
    output_capture.rs
    discovery.rs
  daemon/
    mod.rs
    server.rs
    ipc.rs
    rpc.rs
    lock.rs
    lifecycle.rs
  scenario/
    mod.rs
    schema.rs
    parser.rs
    runner.rs
    assertions.rs
  snapshot/
    mod.rs
    collector.rs
    model.rs
    fallback.rs
  proxy/
    mod.rs
    dap_proxy.rs
  mcp/
    mod.rs
    server.rs
    tools.rs
    resources.rs
    prompts.rs
    schemas.rs
  service/
    mod.rs
    server.rs
    routes.rs
    events.rs
  diagnostics/
    mod.rs
    doctor.rs
    report.rs

tests/
  unit/
  protocol/
  transport/
  integration/
  fixtures/
docs/
  ARCHITECTURE.md
  4D-DAP-TRANSPORT.md
  DAP-COMPATIBILITY.md
  CLI.md
  MCP.md
  CONFIGURATION.md
  SECURITY.md
  TROUBLESHOOTING.md
  AGENT-INTEGRATION.md
```

### 7.1 Core responsibilities

- `SessionManager`: creates, looks up, and closes debugger sessions.
- `DebugSession`: owns one transport and one DAP client.
- `SessionState`: authoritative lifecycle and current execution state.
- `CapabilitySet`: records the DAP capabilities actually negotiated.
- `EventBroker`: publishes asynchronous events and retains a bounded event history.
- `OwnershipManager`: prevents competing debugger controllers.
- `Policy`: checks whether a requested operation is allowed.

### 7.2 DAP client responsibilities

- allocate monotonically increasing request sequence numbers;
- maintain pending requests indexed by `seq`;
- correlate responses by `request_seq`;
- support multiple outstanding requests;
- process events independently of request/response completion;
- enforce per-request timeouts;
- handle malformed messages and unexpected sequence values;
- expose negotiated capabilities;
- distinguish DAP errors from transport errors.

### 7.3 Transport adapter responsibilities

- open and close WebSocket connections;
- encode/decode the verified 4D envelope;
- route messages by `channelId`;
- recognize readiness and failure messages;
- apply bounded message sizes;
- report transport-level diagnostics;
- avoid interpreting DAP payload semantics.

### 7.4 Event broker

The debugger is asynchronous. A `continue` request may return before the next stop occurs. The event broker must therefore:

- publish events as they arrive;
- maintain a bounded event history with sequence/cursor identifiers;
- notify waiting CLI/MCP operations;
- support event filters;
- distinguish event timeout from session termination;
- avoid losing a `stopped` event that arrives immediately after a control request.

---

## 8. Session lifecycle, state machine, and concurrency

### 8.1 Session lifecycle

Use explicit states:

```text
disconnected
  -> connecting
  -> transport_connected
  -> initializing
  -> ready
  -> running <-> stopped
  -> terminated

Any active state -> disconnecting -> disconnected
Any active state -> failed
```

`terminated` and `failed` are terminal for that session instance. A reconnect creates a new session; it must not pretend that the old stack frames or variable references remain valid.

### 8.2 State model

At minimum, store:

```json
{
  "sessionId": "dbg_...",
  "state": "stopped",
  "target": {
    "kind": "4d-server",
    "processOwnership": "launched_by_bridge"
  },
  "connectedAt": "2026-12-29T00:00:00Z",
  "lastEventId": 42,
  "capabilities": {},
  "execution": {
    "running": false,
    "stopped": true,
    "reason": "breakpoint",
    "threadId": 1
  }
}
```

This is an illustrative public model. The implementation must define exact schema and optionality in a versioned JSON schema.

### 8.3 Concurrency rules

- One active controller per debug session.
- Serialize execution-control requests (`continue`, `pause`, `next`, `stepIn`, `stepOut`) to avoid contradictory commands.
- Permit independent read requests where the DAP adapter supports them.
- Permit multiple outstanding DAP requests and out-of-order responses.
- Do not permit a second client to silently take control from an IDE.
- A future read-only observer mode may subscribe to events and inspect cached state without issuing control requests.

### 8.4 Session identifiers

Generate opaque session IDs such as `dbg_01...`. Do not derive them from project names, usernames, or filesystem paths. Accept an explicit `--session` on commands that target an existing session.

### 8.5 Stale references

DAP `variablesReference`, frame IDs, and thread IDs are ephemeral. Invalidate cached references when execution resumes, a thread exits, the session terminates, or the transport reconnects. Return a clear stale-reference error rather than forwarding an invalid handle without context.


### 8.6 Stop generations

Maintain a monotonically increasing `stopGeneration` for each session. Increment it whenever a new stopped state is established. Associate ephemeral frame IDs, variable references, and snapshot handles with the generation in which they were obtained.

Example:

```json
{
  "sessionId": "dbg_01...",
  "stopGeneration": 2,
  "frameId": 19,
  "variablesReference": 103
}
```

When execution resumes, invalidate references from the previous stop generation. A request using a stale reference must fail locally with `STALE_STOP` and instruct the caller to obtain a new snapshot. Do not rely solely on the adapter to reject stale references.

### 8.7 Daemon identity and recovery

The daemon should maintain a lock/identity record containing its PID, IPC endpoint, protocol version, start time, and a random daemon instance ID. On startup, validate that a recorded daemon is actually alive before reusing its endpoint. Never trust a stale PID file as proof that a daemon exists.

If the daemon dies, report that its in-memory session state and transport were lost. Do not silently reconnect and claim the previous session survived. A restarted daemon creates a new session generation.

---

## 9. CLI contract

### 9.1 Global options

```text
4d-debugger [OPTIONS] <COMMAND>

Options:
  -c, --config <PATH>          Configuration file
  -s, --session <ID>           Existing debugger session
      --host <HOST>            Debugger host
      --port <PORT>            Explicit debugger port
      --server-port <PORT>     4D application server port; derive debugger port
  -t, --timeout <DURATION>     Request timeout
  -f, --format <FORMAT>        text | json
  -q, --quiet                  Suppress non-result output
  -v, --verbose                Verbose diagnostics
      --log-level <LEVEL>      error | warn | info | debug | trace
      --no-color               Disable terminal colors
  -h, --help                   Print help
  -V, --version                Print version
```

`--port` and `--server-port` are mutually exclusive. Defaults should be documented and configurable. A proposed local default is host `127.0.0.1`; the debugger port must be derived only after the actual 4D port relationship is verified. Do not hard-code an assumed port relationship as a universal truth.

### 9.2 Command tree

```text
4d-debugger
  version
  doctor
  daemon
    status
    start
    stop
  scenario
    validate
    run
  launch
  attach
  disconnect
  status
  capabilities

  breakpoints
    set
    list
    remove
    clear

  execution
    continue
    pause
    step-over
    step-into
    step-out

  inspect
    threads
    stack
    scopes
    variables
    evaluate

  events
  wait
  snapshot

  mcp
  serve
  proxy
```

Aliases may be added, but the documented command names must remain stable.

### 9.3 Attach

```sh
4d-debugger attach --host 127.0.0.1 --port 19815
```

The example port is illustrative only. Use the verified endpoint for the target 4D version.

Expected behavior:

1. validate arguments and configuration;
2. connect to the 4D transport;
3. establish or negotiate the channel;
4. initialize DAP;
5. record capabilities;
6. establish session ownership;
7. return the session ID and state.

### 9.4 Launch

```sh
4d-debugger launch \
  --executable "/path/to/4D" \
  --project "/path/to/Project.4DProject" \
  --dap \
  --wait-ready
```

Suggested options:

```text
--executable <PATH>       Required executable
--project <PATH>          Project/database path
--arg <ARG>               Additional process argument; repeatable
--env <KEY=VALUE>         Environment variable; repeatable
--working-directory <DIR>
--startup-timeout <DURATION>
--wait-ready              Wait for verified DAP readiness
--keep-process            Preserve launched process after debugger disconnect
```

Do not invent a project argument format. Confirm it for each executable and 4D version.

### 9.5 Status

`status` should return session lifecycle, target information, process ownership, execution state, last event, and negotiated capabilities.

### 9.6 Breakpoints

```sh
4d-debugger breakpoints set \
  --file "/project/Sources/Methods/Calculate.4dm" \
  --line 42 \
  --line 57
```

Optional attributes, only when supported:

- `--condition <EXPR>`
- `--hit-condition <EXPR>`
- `--log-message <TEXT>`

The DAP response is authoritative. Return each breakpoint's verified state, actual line, message, and adapter ID where available.

### 9.7 Execution control

```sh
4d-debugger execution continue
4d-debugger execution continue --wait --timeout 30s
4d-debugger execution pause
4d-debugger execution step-over
4d-debugger execution step-into
4d-debugger execution step-out
```

`continue` should be non-blocking by default. With `--wait`, wait for a subsequent `stopped`, `terminated`, or failure event. Never report that execution has stopped merely because the continue request was accepted.

### 9.8 Inspection

```sh
4d-debugger inspect threads
4d-debugger inspect stack --thread 1
4d-debugger inspect scopes --frame 12
4d-debugger inspect variables --reference 87
4d-debugger inspect variables --reference 87 --start 0 --count 100
4d-debugger inspect evaluate --expression "myVariable"
```

Evaluation contexts may include `watch`, `repl`, or `hover` if supported. Document that evaluation may execute code or have side effects.

### 9.9 Wait and events

```sh
4d-debugger wait --event stopped --timeout 30s
4d-debugger events --follow
4d-debugger events --after 42 --format json
```

Event output in JSONL mode must contain one JSON object per line. Logs and diagnostics go to stderr so stdout remains machine-readable.


## 9A. `doctor`: environment and target diagnostics

`doctor` is a first-class command, not merely a verbose connection attempt.

It should report, where discoverable:

- detected 4D installations and executable paths;
- selected executable, product type, and version/build;
- project path and whether the project appears eligible for the documented debugging mode;
- configured application-server and debugger ports;
- whether a listener is present;
- whether the daemon is running and its protocol version;
- whether the target is reachable;
- whether another debugger may own the slot (or whether ownership is unknown);
- launch prerequisites and likely startup failures;
- platform-specific limitations.

Do not silently select the first discovered executable. If several installations are found, show the candidates and require explicit selection unless configuration already identifies one. Include the selected executable and version in JSON diagnostics and a concise stderr summary in text mode.

A successful TCP connection is not proof that the endpoint speaks DAP. Report transport detection separately from DAP initialization.

## 9B. Scenario mode

Scenario mode is a first-class interface for repeatable debugging workflows.

Commands:

```sh
4d-debugger scenario validate ./debug-scenario.json
4d-debugger scenario run ./debug-scenario.json --format json
```

The scenario format must be versioned and validated against `contracts/scenario.schema.json`. A scenario may describe:

- target launch or attach settings;
- initial breakpoints;
- watch expressions;
- event waits with timeouts;
- snapshots;
- evaluation steps;
- assertions against evaluated results;
- execution-control steps;
- output capture;
- cleanup policy.

Illustrative scenario:

```json
{
  "version": 1,
  "mode": "launch",
  "target": {
    "project": "./Project/MyApp.4DProject"
  },
  "breakpoints": [
    {
      "file": "Sources/Methods/CalcTotal.4dm",
      "line": 12
    }
  ],
  "watch": ["$price", "$qty", "$total"],
  "steps": [
    {
      "wait": "stopped",
      "timeoutMs": 30000
    },
    {
      "snapshot": true
    },
    {
      "evaluate": "$total",
      "assert": {
        "equals": "240"
      }
    },
    {
      "step": "over",
      "waitForStop": true
    }
  ],
  "onExit": "keep-reserved"
}
```

This is an illustrative schema, not a claim that every field or assertion type is implemented. The actual schema must define exact semantics, supported assertion operators, timeout behaviour, and cleanup policies.

Scenario runner requirements:

- deterministic step ordering;
- explicit timeout for every wait;
- structured result for each step;
- stop immediately on failed assertion unless configured otherwise;
- never continue execution implicitly after an assertion failure;
- redact configured secrets in transcripts;
- distinguish scenario failure from debugger transport failure;
- preserve enough event history to explain why a step failed;
- support dry-run/schema validation without connecting to 4D.

A scenario may request evaluation, which can execute code. The same evaluation policy and warnings apply as for direct evaluation.

## 9C. Execution snapshots

Provide `debug_snapshot` in MCP and `snapshot` in the CLI. It is a composite, bounded collection of evidence about the current stopped execution.

A snapshot should include, when available:

- session ID and stop generation;
- stop reason, description, and thread ID;
- current source location;
- stack trace;
- selected scopes and variables;
- requested watch-expression results;
- recent debugger output;
- relevant breakpoint state;
- timestamps and partial-result warnings.

The snapshot collector should return partial results when one sub-operation fails, with explicit per-section status. It must not turn an unavailable `scopes` response into a fabricated empty scope list.

If DAP `scopes` or `variables` proves unreliable for a particular 4D version, a capability-gated fallback may evaluate explicitly requested watch expressions using a verified 4D-supported evaluation context. This fallback must:
- be enabled only after Phase 0 confirms the behaviour;
- label values as evaluation results, not native variable inspection;
- avoid evaluating arbitrary expressions that the caller did not request;
- preserve evaluation errors and type information where available;
- remain subject to evaluation policy.

A snapshot is an inspection record, not a restorable runtime checkpoint. Do not imply that restoring a snapshot can rewind execution.

---

## 10. Stable JSON output and error contract

### 10.1 Response envelope

Every one-shot JSON command should return a stable envelope:

```json
{
  "ok": true,
  "command": "inspect.threads",
  "sessionId": "dbg_01J...",
  "data": {
    "threads": []
  },
  "error": null
}
```

Failure:

```json
{
  "ok": false,
  "command": "inspect.stack",
  "sessionId": "dbg_01J...",
  "data": null,
  "error": {
    "code": "SESSION_NOT_STOPPED",
    "message": "The debuggee is running; stack frames are not available.",
    "retryable": true,
    "details": {}
  }
}
```

Rules:

- Always emit `ok`, `command`, `data`, and `error`.
- `sessionId` may be `null` when no session was established.
- Never put human diagnostics on stdout in JSON mode.
- Do not silently change field names between releases.
- Add optional fields compatibly; breaking changes require a major contract version.
- Include a top-level `schemaVersion` in the released contract.

### 10.2 Exit codes

| Code | Meaning |
|---:|---|
| 0 | Success |
| 1 | General internal failure |
| 2 | Invalid arguments |
| 3 | Invalid configuration |
| 4 | Connection failure |
| 5 | DAP/protocol failure |
| 6 | Session not found |
| 7 | Invalid session state |
| 8 | Timeout |
| 9 | Unsupported capability |
| 10 | Debugger ownership conflict |
| 11 | Process startup failure |
| 12 | Debuggee process exited |
| 13 | Authentication or permission failure |

### 10.3 Error taxonomy

Use stable machine codes, including:

- `INVALID_ARGUMENT`
- `CONFIG_INVALID`
- `CONNECTION_REFUSED`
- `CONNECTION_TIMEOUT`
- `WEBSOCKET_HANDSHAKE_FAILED`
- `TRANSPORT_PROTOCOL_ERROR`
- `DAP_PROTOCOL_ERROR`
- `DAP_REQUEST_TIMEOUT`
- `DEBUGGER_NOT_AVAILABLE`
- `DEBUGGER_ALREADY_ATTACHED`
- `DEBUGGER_OWNERSHIP_CONFLICT`
- `SESSION_NOT_FOUND`
- `SESSION_NOT_READY`
- `SESSION_TERMINATED`
- `SESSION_NOT_STOPPED`
- `PROCESS_START_FAILED`
- `PROCESS_EXITED`
- `BREAKPOINT_UNVERIFIED`
- `THREAD_NOT_FOUND`
- `FRAME_NOT_FOUND`
- `VARIABLE_REFERENCE_STALE`
- `EVALUATION_FAILED`
- `CAPABILITY_UNSUPPORTED`
- `OPERATION_CANCELLED`

Include `retryable` only when the bridge can make a meaningful determination. Do not mark an operation retryable if retrying could duplicate a side effect.

---

## 11. MCP server contract

### 11.1 Design

The MCP server should expose domain-level tools, not raw DAP passthrough. It should be usable by Claude Code, Codex, and other MCP-compatible agents without agent-specific code.

Use stdio transport for local agent integration. Consider Streamable HTTP for a shared persistent service. Keep the debugger engine independent of MCP transport.

### 11.2 Tool inventory

**Session and capabilities**

- `debug_attach`
- `debug_launch`
- `debug_disconnect`
- `debug_status`
- `debug_capabilities`
- `debug_doctor`

**Breakpoints**

- `debug_set_breakpoints`
- `debug_list_breakpoints`
- `debug_remove_breakpoints`
- `debug_clear_breakpoints`

**Execution**

- `debug_continue`
- `debug_pause`
- `debug_step_over`
- `debug_step_into`
- `debug_step_out`
- `debug_wait_for_stop`
- `debug_run` (only if a verified 4D mechanism supports method execution)

**Inspection**

- `debug_get_threads`
- `debug_get_stack_trace`
- `debug_get_scopes`
- `debug_get_variables`
- `debug_evaluate`
- `debug_snapshot`

**Events**

- `debug_get_events`
- `debug_wait_for_event`
- `debug_get_output`

### 11.3 Tool schema examples

`debug_attach`:

```json
{
  "type": "object",
  "properties": {
    "host": { "type": "string", "default": "127.0.0.1" },
    "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
    "timeoutMs": { "type": "integer", "minimum": 100, "default": 10000 }
  },
  "required": ["port"],
  "additionalProperties": false
}
```

`debug_set_breakpoints`:

```json
{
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
}
```

`debug_evaluate`:

```json
{
  "type": "object",
  "properties": {
    "sessionId": { "type": "string" },
    "expression": { "type": "string" },
    "frameId": { "type": "integer" },
    "context": {
      "type": "string",
      "enum": ["watch", "repl", "hover"]
    }
  },
  "required": ["expression"],
  "additionalProperties": false
}
```

`debug_wait_for_stop`:

```json
{
  "type": "object",
  "properties": {
    "sessionId": { "type": "string" },
    "timeoutMs": { "type": "integer", "minimum": 1, "default": 30000 },
    "threadId": { "type": "integer" }
  },
  "required": [],
  "additionalProperties": false
}
```

All tool schemas must be generated or validated from the same typed contract used by the CLI and service. The examples above are illustrative; implementation must add exact return schemas and required-field rules.

### 11.4 Tool behavior

- Return structured content, not prose-only success messages.
- Include session ID and state in every session-scoped result.
- Make control operations explicit and auditable.
- Return capability errors when a requested feature is unsupported.
- Use bounded results for variables and events.
- Do not hide evaluation side effects.
- Ensure MCP cancellation propagates to pending waits and requests where safe.

### 11.5 MCP resources

Recommended resources:

| URI | Purpose |
|---|---|
| `4d-debugger://session` | Current session summary |
| `4d-debugger://state` | Current execution state |
| `4d-debugger://capabilities` | Negotiated capabilities |
| `4d-debugger://breakpoints` | Breakpoint list |
| `4d-debugger://threads` | Current threads |
| `4d-debugger://stack/{threadId}` | Stack trace for a thread |
| `4d-debugger://events` | Recent event history |

Resources should return current or clearly timestamped cached state. They must not imply that cached state is live when the session is disconnected.

### 11.6 MCP prompts

Provide reusable prompts:

- `debug-investigate-exception`
- `debug-investigate-breakpoint`
- `debug-analyze-call-stack`
- `debug-investigate-variable`

Prompts should instruct the agent to gather evidence before proposing code changes, distinguish observed values from hypotheses, and avoid resuming execution before the user or workflow authorizes it.

### 11.7 MCP session ownership

The MCP process that owns a session must keep it alive for the duration of that process, unless it delegates ownership to the persistent service. If multiple MCP clients connect to the service, enforce the same controller/observer policy as the CLI.

---

## 12. Debugger operations and agent workflows

### 12.1 Breakpoint semantics

The bridge must preserve DAP breakpoint semantics:

- source path and line;
- adapter-returned breakpoint ID;
- verified/unverified status;
- adjusted line if the adapter relocates it;
- message explaining an unverified breakpoint;
- condition, hit condition, and log message only if supported.

When a source file is updated, the bridge should replace the breakpoint set for that source according to DAP semantics rather than append duplicates indefinitely.

### 12.2 Stack and scope inspection

A stack trace result should include:

- thread ID;
- frame ID;
- frame name;
- source identity and path;
- line and column;
- presentation metadata where available.

Scopes should include name, variables reference, expensive flag, and named/indexed variable counts where available.

### 12.3 Variables

The variables API must support:

- `variablesReference`;
- `start` and `count` pagination;
- named and indexed filtering where supported;
- nested variable references;
- type, value, evaluate name, and presentation hints;
- bounded depth and item count.

Never assume that variable values are JSON primitives. Preserve the DAP value as text and expose DAP metadata separately.

### 12.4 Evaluation

Evaluation is potentially executable behavior. The default policy should permit evaluation only in a stopped session and should make the operation visible in logs. A restricted profile may disable it entirely.

Return:

- expression;
- result text;
- type;
- variables reference;
- named/indexed counts;
- memory reference, if present;
- evaluation error, if present.

Do not claim an expression was evaluated if the adapter rejected it.

### 12.5 Agent workflow: investigate an exception

1. Attach or launch the target.
2. Read capabilities and session state.
3. Set breakpoints at relevant source locations if needed.
4. Wait for a stop or exception event.
5. Retrieve the stopped thread and stack trace.
6. Inspect local and relevant scope variables.
7. Evaluate only targeted expressions.
8. Summarize observed facts, hypotheses, and missing evidence.
9. Step or continue only when the workflow authorizes it.

### 12.6 Agent workflow: reproduce a bug

1. Launch a development project with DAP enabled.
2. Set breakpoints at the suspected method or command.
3. Trigger the scenario through the user's normal test or application workflow.
4. Wait for the stop event.
5. Capture stack, scopes, variables, and relevant output.
6. Step through the execution path.
7. Record the event timeline.
8. Disconnect without terminating the 4D process unless explicitly requested.

### 12.7 Agent workflow: regression investigation

1. Attach to the test process.
2. Set a breakpoint at the changed method.
3. Run the regression case.
4. Compare observed values with expected invariants supplied by the test.
5. Capture a structured diagnostic record.
6. Do not automatically edit source or rerun destructive tests.

### 12.8 High-level orchestration

A later release may provide `debug_inspect_current_execution`, which composes stack, scopes, and selected variables into one bounded response. Keep the primitive tools available so agents can choose narrower operations.

---

## 13. Configuration

### 13.1 Configuration sources

Proposed precedence, highest first:

1. command-line arguments;
2. environment variables;
3. project configuration;
4. user configuration;
5. built-in defaults.

### 13.2 Files

User configuration should live in the platform-appropriate application configuration directory. A project-local file may be `.4d/debugger.toml`.

Example:

```toml
[connection]
host = "127.0.0.1"
timeout_ms = 10000

[process]
startup_timeout_ms = 60000
preserve_process_on_disconnect = true

[output]
format = "text"
color = "auto"

[security]
allow_evaluate = true
allow_process_launch = true
allow_remote_hosts = false
```

Do not store credentials in plaintext configuration unless the protocol requires it and a secure platform credential store is unavailable. Prefer environment or OS-backed secret storage.

### 13.3 Environment variables

```text
FOURD_DEBUGGER_HOST
FOURD_DEBUGGER_PORT
FOURD_DEBUGGER_SERVER_PORT
FOURD_DEBUGGER_TIMEOUT
FOURD_DEBUGGER_LOG_LEVEL
FOURD_DEBUGGER_CONFIG
```

Do not log secret values.

### 13.4 Validation

Validate port ranges, durations, paths, mutually exclusive settings, and security policy before starting a process or connecting.


## 13A. Daemon IPC contract

The daemon is the authoritative session owner. CLI and MCP clients communicate with it through a local IPC protocol.

### 13A.1 Transport

- macOS/Linux: Unix domain socket.
- Windows: named pipe.
- NDJSON framing initially: one request or response per line.
- Every request has a unique `requestId`.
- Every response echoes `requestId`.
- The IPC protocol has an explicit `protocolVersion`.
- Enforce maximum line/message size and per-request timeout.
- Authenticate local clients using OS-level filesystem/pipe permissions and, where appropriate, a per-daemon random capability token stored with restrictive permissions.

### 13A.2 Example request

```json
{
  "protocolVersion": 1,
  "requestId": "req_01...",
  "method": "session.status",
  "params": {
    "sessionId": "dbg_01..."
  }
}
```

### 13A.3 Example response

```json
{
  "protocolVersion": 1,
  "requestId": "req_01...",
  "ok": true,
  "result": {
    "sessionId": "dbg_01...",
    "state": "stopped",
    "stopGeneration": 3
  },
  "error": null
}
```

### 13A.4 Events

The daemon should support event subscriptions with a cursor or `afterEventId` value. Events must be distinguishable from responses and include a daemon instance ID, session ID, event ID, timestamp, and event payload.

Clients that reconnect to the daemon should be able to request retained events after a cursor. If the requested cursor predates the retained history, return an explicit `EVENT_HISTORY_GAP` marker.

### 13A.5 Controller and observer policy

One controller owns execution control for a session. Observer clients may read state and subscribe to events if policy permits. Do not allow two controllers to race `continue`, `pause`, or stepping operations.


---

## 14. Persistent service and HTTP API

### 14.1 Purpose

The optional service allows a single debugger connection to be shared by CLI and MCP clients while preserving one authoritative session state and event stream.

### 14.2 Binding and security

Default to loopback only. Do not bind a debugger-control service to a public interface without explicit configuration and authentication. The service must not expose the raw 4D debugger endpoint to the network.

### 14.3 Proposed endpoints

```text
GET    /health
GET    /sessions
POST   /sessions
GET    /sessions/{sessionId}
DELETE /sessions/{sessionId}

GET    /sessions/{sessionId}/capabilities
GET    /sessions/{sessionId}/breakpoints
PUT    /sessions/{sessionId}/breakpoints
DELETE /sessions/{sessionId}/breakpoints

GET    /sessions/{sessionId}/threads
GET    /sessions/{sessionId}/threads/{threadId}/stack
GET    /sessions/{sessionId}/frames/{frameId}/scopes
GET    /sessions/{sessionId}/variables/{variablesReference}
POST   /sessions/{sessionId}/evaluate

POST   /sessions/{sessionId}/continue
POST   /sessions/{sessionId}/pause
POST   /sessions/{sessionId}/step-over
POST   /sessions/{sessionId}/step-into
POST   /sessions/{sessionId}/step-out

GET    /sessions/{sessionId}/events
```

Use SSE or WebSocket for event subscriptions. SSE is sufficient for a read-only event feed; WebSocket may be useful if bidirectional control is required.

### 14.4 Single source of behavior

CLI, MCP, and HTTP must call the same core methods. Do not implement three independent protocol clients or business-logic paths.

### 14.5 Service lifecycle

A proposed command is:

```sh
4d-debugger serve --host 127.0.0.1 --port 19816
```

Add `service status`, `service stop`, or automatic backgrounding only if process lifecycle, PID ownership, and stale lock recovery can be implemented reliably.


## 14A. Optional local DAP proxy

A DAP proxy may expose a conventional local DAP endpoint to clients that already implement DAP. This is an adapter over the daemon, not a second DAP client connected independently to 4D.

Requirements:

- loopback-only binding by default;
- one controlling DAP client per session;
- correct DAP framing and sequence correlation;
- forwarding of supported requests, responses, and events;
- transparent propagation of unsupported-capability and ownership errors;
- no bypass of daemon policy or audit;
- explicit mapping for any 4D-specific operations that cannot be represented as standard DAP.

Do not include the proxy in the 1.0 critical path unless an identified DAP-native agent needs it. MCP and CLI remain the primary agent interfaces.

---

## 15. Security, permissions, and safety

### 15.1 Local-first

- Bind locally by default.
- Do not expose the 4D debugger port publicly.
- Do not forward debugger traffic through an unauthenticated proxy.
- Require explicit configuration for remote hosts.
- Never log credentials or sensitive variable contents by default.

### 15.2 Debugger ownership

Represent ownership as:

- `AVAILABLE`
- `OWNED_BY_THIS_BRIDGE`
- `OWNED_BY_EXTERNAL_DEBUGGER`
- `UNKNOWN`

If another debugger is attached, fail with a clear ownership conflict. Never attempt to steal or forcibly detach an external debugger.

### 15.3 Permission profiles

Recommended profiles:

| Profile | Allowed operations |
|---|---|
| `read-only` | Status, capabilities, cached events, inspection when stopped |
| `inspect` | Read-only plus stack/scopes/variables and safe evaluation if enabled |
| `debug` | Breakpoints and execution control |
| `full-control` | Debug plus process launch and explicitly authorized process management |

The effective profile should be the intersection of server policy and client request. A client must not elevate its own permissions.

### 15.4 Evaluation and process launch

Evaluation can execute code and have side effects. Process launch can open projects and execute startup code. Both should be configurable and auditable.

### 15.5 Data minimization

- Bound event history.
- Bound variable depth and count.
- Redact configured secrets from logs.
- Avoid persisting inspected variable values unless the user explicitly enables diagnostic recording.
- Clear ephemeral DAP references on resume and disconnect.

### 15.6 Audit trail

Record operation type, timestamp, session ID, outcome, and caller identity where available. Do not record full evaluated expressions or variable values by default.

---

## 16. Source mapping and data representation

### 16.1 Source identity

Preserve both:

- the source path reported by DAP;
- the resolved local path used by the client.

Also preserve source name, source reference, line, and column. Do not rewrite the adapter's original path in the raw diagnostic record.

### 16.2 Path mapping

Support explicit remote-to-local path mappings for cases where 4D reports a path that differs from the developer's local filesystem.

Example configuration:

```toml
[[source_mappings]]
remote = "/server/work/Project"
local = "/Users/developer/work/Project"
```

The mapping algorithm must be deterministic, platform-aware, and tested for case sensitivity and path separators.

### 16.3 Variable representation

Keep DAP fields intact where possible:

- `name`
- `value`
- `type`
- `variablesReference`
- `evaluateName`
- `presentationHint`
- `namedVariables`
- `indexedVariables`
- memory reference, if available.

Do not flatten nested values into a lossy string-only tree.

### 16.4 Future LSP integration

A future integration with a 4D language server may provide source navigation, symbol context, diagnostics, and method metadata. Keep it optional: the debugger must work without an LSP server.

---

## 17. Reliability, timeouts, and failure recovery

### 17.1 Proposed default timeouts

| Operation | Initial default |
|---|---:|
| Transport connect | 10 s |
| DAP initialize | 15 s |
| Set breakpoints | 10 s |
| Threads / stack / scopes / variables | 10 s |
| Evaluate | 15 s |
| Wait for stop | 30 s |
| Process startup | 60 s |

All should be configurable. These are initial product defaults, not protocol guarantees.

### 17.2 Request handling

- Support multiple outstanding requests.
- Correlate responses by DAP sequence fields.
- Handle events while requests are pending.
- Bound request queues and message sizes.
- Cancel timed-out requests locally; do not assume the adapter cancels the underlying operation.
- Distinguish request timeout from transport disconnection.

### 17.3 Reconnect

Do not automatically reconnect and claim the session is intact. A new transport may have lost breakpoints, stack frames, variable references, and execution state. If reconnect is implemented later, it must create a new session generation and clearly report which state was restored or re-established.

### 17.4 Process exit

If the launched process exits, publish `exited`/`terminated` state as appropriate, capture exit diagnostics, invalidate the session, and return the process exit status separately from the CLI's own exit code.

### 17.5 Output limits

Bound stdout/stderr capture and event history. Expose truncation indicators and byte/item counts.

---

## 18. Testing and compatibility strategy

### 18.1 Unit tests

Test:

- DAP message encoding and decoding;
- request sequence allocation;
- response correlation;
- event dispatch;
- capability parsing;
- lifecycle transitions;
- JSON output contract;
- configuration precedence and validation;
- error-code mapping;
- source path mapping;
- stale variable-reference invalidation.

### 18.2 Mock transport tests

Build a local mock WebSocket server that reproduces the verified 4D envelope. Test:

- successful handshake;
- channel negotiation;
- readiness;
- rejected connection;
- malformed envelope;
- unknown channel ID;
- out-of-order DAP responses;
- events arriving during pending requests;
- delayed responses and timeouts;
- breakpoint verification and rejection;
- stopped/continued events;
- disconnect and termination;
- abrupt socket closure.

Fixtures must be sanitized and derived from observed protocol behavior, not invented as production facts.

### 18.3 Real 4D integration tests

Against supported 4D builds and a small interpreted test project:

1. launch with DAP mode;
2. wait for readiness;
3. attach and initialize;
4. query capabilities;
5. set and verify breakpoints;
6. trigger a breakpoint;
7. inspect threads and stack;
8. inspect scopes and variables;
9. evaluate a controlled expression;
10. step over, into, and out where supported;
11. continue;
12. detach;
13. verify that the 4D process remains alive when configured to be preserved.

Also test:

- database/project open failure;
- process exits during startup;
- external debugger already attached;
- unsupported or compiled project mode;
- invalid source path;
- remote host unavailable;
- adapter version differences;
- MCP client disconnect;
- CLI timeout;
- server termination while stopped.

### 18.4 Platform matrix

Build and test on:

- macOS arm64;
- macOS x86_64 where supported by the 4D target;
- Windows x86_64;
- Linux x86_64;
- Linux arm64 as a build/compatibility target where practical.

Do not claim runtime compatibility on a platform until both the 4D endpoint and bridge have been tested there.

### 18.5 Compatibility matrix

Maintain a versioned table recording:

- 4D product and version;
- operating system;
- DAP launch support;
- attach support;
- remote debugging support;
- verified DAP requests/events;
- known limitations;
- test date and evidence.

Capability negotiation remains authoritative at runtime.

---

## 19. Delivery plan and milestones

### Phase 0 — Protocol reconnaissance

**Deliverable:** `docs/4D-DAP-TRANSPORT.md` / `docs/transport-findings.md`

- Validate the supplied Phase 0 kit and its fake-server positive controls.
- Inspect official extension source or installed extension package.
- Capture sanitized VS Code traffic.
- Test transport hypotheses separately.
- Verify endpoint, envelope, channel, readiness, ownership, and disconnect behaviour.
- Establish a real 4D fixture project.
- Capture golden transcripts for successful and failed sessions.

**Exit gate:** A standalone client completes a real debugging session outside VS Code, and the transport is described with evidence. Unknowns are listed with experiments that would resolve them.

### Phase 1 — Protocol core and test harness

- Implement WebSocket/TCP transport adapter based on Phase 0 evidence.
- Implement DAP request correlation and event dispatch.
- Implement capability negotiation.
- Implement state machine and stop-generation invalidation.
- Implement fake adapter and golden transcript tests.
- Implement bounded event history.

**Exit gate:** The DAP client initializes against real 4D and reliably processes requests and events.

### Phase 2 — Daemon, IPC, and CLI

- Implement daemon lifecycle and local IPC.
- Implement session ownership and controller/observer policy.
- Implement process discovery and supervision.
- Implement `doctor`.
- Implement attach, launch, status, capabilities, breakpoints, execution, and inspection.
- Implement stable JSON output and exit codes.
- Implement event and process-output cursors.

**Exit gate:** Separate CLI invocations can operate on the same live session, and daemon failure is reported without pretending the session survived.

### Phase 3 — Snapshots and scenario mode

- Implement composite snapshot collection.
- Add capability-gated fallbacks based on measured 4D behaviour.
- Implement scenario schema and validation.
- Implement scenario runner, assertions, structured step results, and cleanup policy.
- Add deterministic fixture scenarios.

**Exit gate:** A scripted workflow can launch/attach, stop, snapshot, evaluate an explicitly requested expression, assert a result, and report a reproducible outcome.

### Phase 4 — MCP and agent integration

- Implement stdio MCP server delegating to the daemon.
- Expose agent-oriented tools, resources, and prompts.
- Add cancellation and ownership handling.
- Write the `4d-debugger` skill.
- Test with at least one MCP agent and one shell-only agent.

**Exit gate:** An agent can complete a documented investigation workflow without raw DAP knowledge.

### Phase 5 — Reliability, security, and optional proxy

- Harden lifecycle and ownership.
- Add permission profiles and audit records.
- Add source mapping and output redaction.
- Add DAP proxy if there is a concrete consumer.
- Expand platform and real-server compatibility tests.
- Conduct an agent evaluation against a deliberately planted bug.

**Exit gate:** No known unsafe debugger takeover, unexpected process termination on ordinary detach, or silent stale-reference use.

### Phase 6 — Optional HTTP service

- Add local HTTP/SSE interface only if there is a concrete consumer.
- Reuse daemon operations and policy.
- Add explicit authentication if binding beyond loopback is ever supported.

**Exit gate:** Multiple front ends can use one authoritative session without duplicate debugger connections.

### Suggested milestone labels

- `0.1` — transport proof of concept;
- `0.2` — DAP client and fake adapter;
- `0.3` — daemon and IPC;
- `0.4` — attach/launch CLI and doctor;
- `0.5` — inspection, snapshots, and execution;
- `0.6` — scenario runner;
- `0.7` — MCP and agent skill;
- `0.8` — reliability and optional DAP proxy;
- `0.9` — release candidate and agent evaluation;
- `1.0` — stable public contracts.

---

## 20. Repository, documentation, and release requirements

### 20.1 Repository

Create a separate repository:

```text
miyako/4d-debugger
```

Keep it separate from `tool4d-lsp-stdio`. The debugger is stateful, asynchronous, and controls a running process; an LSP bridge is primarily request/response and has different lifecycle and safety requirements.

Share conventions, release automation, configuration patterns, JSON envelopes, diagnostics, and documentation style where practical. Do not merge the runtime processes or make the debugger depend on the LSP server.

### 20.2 Executable and packaging

- Binary name: `4d-debugger`.
- Provide native release archives for supported targets.
- Include checksums and release signatures where feasible.
- Keep the CLI usable without a package manager.
- Publish an SBOM and dependency/license inventory.

### 20.3 Skills repository integration

Add a skill at:

```text
miyako/skills/4d-skills/skills/4d-debugger/SKILL.md
```

The skill should explain:

- when to attach versus launch;
- how to check capabilities;
- how to set breakpoints;
- how to wait for a stop;
- how to inspect stack and variables;
- how to evaluate safely;
- how to step and continue;
- how to disconnect without terminating the server;
- how to interpret common errors;
- how to avoid claiming unsupported capabilities.

The skill should call the CLI or MCP tools rather than duplicating protocol knowledge.

### 20.4 Required documentation

- `README.md`
- `docs/ARCHITECTURE.md`
- `docs/4D-DAP-TRANSPORT.md`
- `docs/DAP-COMPATIBILITY.md`
- `docs/CLI.md`
- `docs/MCP.md`
- `docs/CONFIGURATION.md`
- `docs/SECURITY.md`
- `docs/TROUBLESHOOTING.md`
- `docs/AGENT-INTEGRATION.md`
- `CONTRIBUTING.md`
- `CHANGELOG.md`

### 20.5 Versioning

Version the executable and public JSON/MCP contracts. Prefer additive changes. If a CLI command, output field, error code, or MCP tool schema must change incompatibly, document the migration and use a major version.

---

## 21. Acceptance criteria for version 1.0

A 1.0 release is acceptable when all of the following are true.

### Protocol

- The bridge connects using the verified 4D WebSocket transport and envelope.
- Channel negotiation and lifecycle are tested.
- DAP initialization and capability negotiation work.
- DAP events are received asynchronously and delivered reliably to waiters.

### Debugging

- Attach works against a supported 4D target.
- Launch works for documented supported executables and versions.
- Breakpoints can be set, listed, removed, and verified.
- Continue, pause, step over, step into, and step out work where advertised.
- Threads, stack frames, scopes, and variables can be inspected.
- Evaluation works where supported and is subject to policy.
- Disconnect does not terminate the debuggee by default.

### Daemon and IPC

- Daemon owns interactive sessions.
- Local IPC is versioned, bounded, and permission-protected.
- CLI and MCP can use the same session without opening duplicate debugger connections.
- Daemon restart or failure is reported as loss of the previous session.
- Controller and observer permissions are enforced.

### Scenarios and snapshots

- Scenario files validate against a versioned schema.
- Scenario steps have explicit timeouts and structured results.
- Assertions fail visibly and do not implicitly resume execution.
- Snapshot reports partial results and does not fabricate missing data.
- Stop-generation invalidation prevents stale frame/variable use.

### CLI

- Commands and global options are documented.
- JSON output follows a versioned schema.
- Exit codes are stable and documented.
- Stdout remains machine-readable in JSON/JSONL modes.
- Timeouts and errors are distinguishable.

### MCP

- Stdio MCP transport works.
- Tool schemas are typed and documented.
- Tools expose session, breakpoint, execution, inspection, and event operations.
- Resources expose current state and capabilities.
- A coding agent can complete an investigation workflow without raw DAP knowledge.

### Reliability and security

- External debugger ownership conflicts are detected or conservatively reported as unknown.
- The bridge never silently steals an IDE session.
- Stale frame and variable references are invalidated.
- Event and output buffers are bounded.
- Local-only binding is the default for the optional service.
- Evaluation and process launch can be disabled by policy.

### Distribution

- Native binaries are published for the supported platform matrix.
- Integration tests run against at least one supported real 4D build.
- Compatibility limitations are documented.
- Checksums and release notes are published.

---

## 22. Open questions and implementation risks

These questions must be resolved during Phase 0 or explicitly recorded as limitations:

1. What exact WebSocket endpoint does `--dap` expose?
2. Is the debugger port always derived from the application server port, and under which configurations?
3. What is the exact `DAP` envelope schema?
4. How is `channelId` assigned and validated?
5. Is `DAP_READY` a stable public readiness contract?
6. Can a standalone client attach without the VS Code extension?
7. What authentication or authorization is required for remote connections?
8. Which 4D versions and products support the same transport?
9. Which DAP capabilities and requests are implemented?
10. How are source paths represented across local and remote environments?
11. Can multiple debug channels coexist?
12. What are the exact detach and local-debugger restoration semantics?
13. How does the adapter behave when the project is compiled or not in an eligible interpreted mode?
14. What happens when the server restarts or the WebSocket is interrupted?
15. Can a daemon safely own a session across CLI and MCP client restarts?
16. Which OS IPC mechanism and permission model are appropriate on each supported platform?
17. Can DAP-native clients be supported through a proxy without violating 4D's single-debugger ownership rule?
18. Which scenario assertion types are meaningful and stable for 4D evaluation results?
19. Can `debug_run` invoke a method through a verified adapter-specific mechanism, or must it remain out of scope?
20. Can watch-context evaluation provide a reliable fallback when scopes/variables are unavailable, and what are its side effects?

Do not block the entire project on optional capabilities. Implement a conservative minimum feature set and report capabilities accurately.

---

## 23. Future enhancements

Potential post-1.0 features:

- `debug_inspect_current_execution` high-level orchestration;
- structured diagnostic snapshots of inspected state (not restorable runtime checkpoints);
- event transcripts with configurable redaction;
- read-only observer clients;
- advanced source mapping;
- LSP-assisted source and symbol context;
- CI-oriented breakpoint scripts;
- reusable debugging recipes;
- additional process discovery and launch profiles;
- remote service mode with explicit authentication and transport security.

---

## 24. Final architectural recommendation

Build `4d-debugger` as a standalone Rust project with:

1. a transport adapter proven by Phase 0 evidence (do not assume WebSocket until verified);
2. a standards-oriented DAP client;
3. a persistent local daemon as the authoritative owner of interactive sessions;
4. a stateful debugger engine, event broker, and stop-generation model;
5. a stable CLI and local IPC contract;
6. composite execution snapshots and declarative scenario mode;
7. an MCP server using the same core;
8. an optional local DAP proxy for DAP-native clients;
9. an optional HTTP/SSE interface only when justified by a real consumer.

The most important architectural decisions are to **separate the 4D transport from DAP semantics** and to **make the daemon the authoritative owner of interactive sessions**. The most important product decisions are to **expose snapshots and scenarios as high-level agent workflows** and to **keep the CLI, MCP server, and optional DAP proxy on one shared core**. The most important project-management decision is to **make transport reconnaissance the first mandatory gate**.

Do not begin by guessing the WebSocket protocol or by writing a large MCP tool catalogue around unverified assumptions. First prove that a standalone client can speak to the 4D endpoint, then build the reusable engine and interfaces on top of that evidence.


---

## 25. v0.2 change log and proposal disposition

This section records the substantive changes from v0.1 and distinguishes adopted design ideas from observations that still require evidence.

### 25.1 Adopted

- Persistent daemon is now a first-class architectural component for interactive sessions.
- CLI and MCP delegate to the daemon through a versioned local IPC contract.
- Scenario mode is a first-class interface for repeatable debugging, assertions, and CI.
- Composite snapshots are the primary high-level inspection abstraction for agents.
- Stop generations invalidate ephemeral DAP frame and variable references.
- `doctor` provides deterministic environment, executable, project, and endpoint diagnostics.
- Optional local DAP proxy is included as a later integration path.
- Process output buffering, cursors, daemon identity, and orphan-process handling are explicit requirements.
- Phase 0 uses a fake adapter, positive controls, golden transcripts, and competing transport hypotheses.
- MCP tool descriptions must communicate preconditions, effects, and limitations.

### 25.2 Adopted conditionally

- Watch-context evaluation as a fallback for `scopes`/`variables`: only after real 4D tests establish the exact behaviour.
- `debug_run`: only if a real and repeatable 4D-supported invocation mechanism is verified.
- DAP proxy: optional; not a 1.0 blocker unless a DAP-native client is selected as a release requirement.
- HTTP/SSE: optional and deferred until a concrete consumer exists.
- Automatic daemon startup: preferred, but must be implemented with robust process identity, lock recovery, and platform-specific IPC permissions.

### 25.3 Not assumed as fact

The following claims must remain hypotheses until supported by captured traffic or repeatable tests:

- The debugger endpoint is always plain TCP DAP.
- The debugger endpoint is always WebSocket.
- The DAP payload is always wrapped in a `DAP` field.
- `channelId` is always required or has a particular type.
- `DAP_READY` is a stable readiness contract across all products and versions.
- `scopes` and `variables` are universally broken.
- `pause` is universally unsupported.
- normal completion never emits `terminated` or `exited`;
- `evaluate` with `context: "repl"` always executes a method;
- the local debugger is never restored after remote detach;
- every 4D product/version has identical launch and attach semantics.

### 25.4 Phase 0 evidence standard

A transport or behaviour claim is accepted only when accompanied by at least one of:

- a sanitized golden transcript;
- a packet or WebSocket capture;
- a repeatable integration test;
- a documented experiment with exact product version/build and operating system.

“Probably”, “seems to”, and undocumented assumptions are not acceptable in the compatibility specification. If something remains unknown, record the experiment that would settle it.
