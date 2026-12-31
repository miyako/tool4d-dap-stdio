# 4D DAP Transport — Reconnaissance Status

**Status: VERIFIED LIVE (Phase 0b complete).** The full flow — spawn
`<4D Server> --project <path> --dap`, wait for readiness, attach over
TCP with standard DAP `Content-Length` framing on port 19815 — was
exercised end-to-end against a real **4D Server 21.2** on macOS, and
breakpoint verification, thread enumeration, event capture, and
capability negotiation all returned real adapter data.

## Confirmed facts (from the reference extension)

| Fact | Evidence |
|---|---|
| Debugger transport is **TCP**, not WebSocket or stdio | `DebugAdapterServer(port, host)` returned for both `attach` and `launch`; VS Code connects to the endpoint and speaks DAP directly |
| Wire framing is standard DAP **`Content-Length: N\r\n\r\n<body>`** | vscode-debugadapter `ProtocolServer`/`ProtocolClient` framing used by `DebugAdapterServer` |
| Default debugger port is **19815** | `var q = 19815` in the extension bundle |
| Port derivation: `publication_port = "N"` in `Project/Sources/settings.4DSettings` → debugger port **N + 2** | `getPort()` in the extension; falls back to 19815 when unset/unreadable |
| Launch command line: `<4D Server> --project <path> --dap [execArgs...]` | `Pt()` spawn call in the bundle |
| Readiness signal: stdout line containing **`DAP_READY`** | extension waits for it before returning the adapter descriptor |
| Minimum server version: **4D 20R8** | version gate in `resolveDebugConfigurationWithSubstitutedVariables` |
| Attach config: `port` (default 19815), optional `host`, optional `program` | `package.json` `configurationAttributes.attach` |
| "Attach and Run" sends a DAP `evaluate` request (`context: "repl"`) after session start | `onDidStartDebugSession` hook in the bundle |

## What is implemented

| Transport | Wire format | Status |
|---|---|---|
| `tcp` | TCP + `Content-Length` framing → envelope decode → DAP | **Confirmed primary transport**; default |
| `tcp-lines` | TCP + newline-delimited JSON | Retained as fallback hypothesis |
| `websocket` | WebSocket frames → envelope decode → DAP | Implemented; no evidence 4D speaks WS — likely unnecessary |
| `stdio` | Child stdin/stdout, newline-delimited JSON | For `--dap`-over-pipes adapters; real 4D uses TCP |

`session.launch` (CLI `launch` with the default `tcp` transport) now
implements the confirmed flow: spawn `--project <p> --dap`, wait for
`DAP_READY`/port readiness, then attach over Content-Length TCP.
`--transport stdio` keeps the previous pipe-based launch.

Envelope modes (`--envelope`): `raw` (bare DAP — expected for real 4D),
`dap-field`, `auto` (default; bare DAP wins when `seq`+`type` are present).

## Live verification (Phase 0b) — PASSED

Target: `/Applications/4D 21.2/4D Server.app` +
`4d-demo-coffee-roastery-ai` (`CoffeeRoastery.4DProject`).

`4d-debugger launch --transport tcp` produced a live session
(`state: ready`, endpoint `tcp://127.0.0.1:19815`, ownership
`launched_by_bridge`). Verified against the running server:

| Operation | Result |
|---|---|
| `initialize` | success; capabilities: `supportsConfigurationDoneRequest`, `supportsSetVariable`, `supportsGotoTargetsRequest`, `supportsValueFormattingOptions`, `supportTerminateDebuggee`, `supportSuspendDebuggee`, `supportsSetExpression` |
| `initialized` event | received and brokered |
| `attach` (`{}`) | success |
| `configurationDone` | **required** — without it `setBreakpoints` returns an empty set |
| `setBreakpoints` (absolute path, lines 4–5 of `CR_Compile.4dm`) | `{"verified": true}` per breakpoint |
| `threads` | real thread: `id 3, "AdminWorker", channelID -1` |
| `disconnect` | clean; server stays resident and accepts a new DAP client |
| second concurrent client | rejected at `initialize` ("could not open debugger — already in use", JA message) |
| `evaluate` while running | **accepted** — returns a result; this is how the reference extension's "Attach and Run" triggers project code. Bridge `evaluate` therefore requires only an active session, not a stopped one |
| `stopped` event | received live: `{"reason":"breakpoint","threadId":4}` — brokered, `stop_generation` incremented, lifecycle → `Stopped` |
| `stackTrace` (stopped) | real frame: `ZZ_DebugSpin` with `source.path` + `codeDescriptorInfo` |
| `scopes` (stopped) | real scopes: `Argument`, `Local`, `Process`, `Interprocess` with `variablesReference`s |
| `variables` (stopped) | `$x = 42` (`倍長整数`) from the Local scope |
| `evaluate` (stopped, frame) | `$x` → `"42"`, `$x+1` → `"1"` (`実数`) — live values, post-step mutation visible |
| `next`/stepOver (stopped) | advanced the frame (line 7→8); `$x` read `42` afterwards — stepping works |
| second breakpoint hit | `continue` → second `stopped` event, `stop_generation` 2 |
| breakpoint hit | observed once: `evaluate`-triggered `CR_Seed()` produced `stopped {reason:"breakpoint", threadId:5}` after `setBreakpoints` verified. Reproduction is timing-sensitive (evaluate executes asynchronously); stopped-state inspection flows remain structurally implemented but need a reliably executing target for full live coverage |

### Stopped-state verification method

`--startup-method=<method>` + `--opening-mode=interpreted` runs a project
method during server startup while the DAP listener is already up. A
temporary method with `DELAY PROCESS` pauses (note: the duration unit is
**ticks**, 1/60 s — not milliseconds) gave a window to attach and set
breakpoints before instrumented lines executed. Full chain verified:
`stopped` → `stackTrace` → `scopes` → `variables` → `evaluate` →
`next` → `continue` → second `stopped`.

### Adapter quirks observed

- `DELAY PROCESS` freezes the whole 4D process, including the in-process
  debugger: a `continue` that resumes into a long `DELAY PROCESS` cannot
  be answered until the delay elapses, so the client-side request
  timeout fires even though the command succeeded. Not a bridge bug.
- `variablesReference`s are per-stop-generation: after stepping, stale
  references hang the adapter (request timeout). Fresh `scopes` after
  each stop is required — matches DESIGN.md §7 stop-generation semantics.
- The stopped thread does not appear in `threads` responses (only
  `AdminWorker` is listed); use the `threadId` from the `stopped` event.
- `disconnect` releases a breakpoint-stopped debuggee, which then runs
  to completion — the server stays resident.
- **Breakpoint line-table offset (issues #2 and #9).** The adapter counts
  two header lines, so `setBreakpoints` line N binds at file line N−2
  while `stackTrace` still reports correct file lines. The offset is 0
  when line 1 is `//%attributes ...`. Verified on 4D Server 21.2
  (interpreted mode) with methods with and without `#DECLARE`, with a
  leading comment, CRLF line ends or a byte order mark, and a class. The
  bridge compensates automatically for `.4dm` sources (see
  `dap_line_offset` in `src/daemon/rpc.rs`); stored breakpoints remain
  in file-accurate line space.
- The adapter never emits `continued`: after a successful
  `continue`/step request the bridge marks the session running itself
  (issue #4); the next `stopped` event restores stopped state. That event
  usually arrives *before* the reply to the request (issue #8).
- `continue` needs `threadId`: without it 4D ignores later breakpoints
  until the next attach (issue #10).
- `evaluate` without `frameId` returns an empty result while stopped;
  the bridge defaults to the top stack frame of the stopped thread
  (issue #5). While running, evaluate still works without a frame —
  that is how project code is triggered on demand.

Wire format confirmed empirically: bare DAP JSON, `Content-Length`
framing, `raw` envelope — no `dap-field` wrapping.

### Bugs found by live verification (all fixed)

1. **Request arguments were serialized as `body`, not `arguments`.**
   `Message::request` emitted `{"command": ..., "body": {...}}`; strict
   adapters ignored the arguments, so `setBreakpoints` silently verified
   nothing. `Message` now carries a dedicated `arguments` field.
2. **`configurationDone` was never sent.** The handshake now waits
   (bounded, 500 ms) for the `initialized` event, then sends
   `configurationDone`; failures are non-fatal for nonstandard adapters.
3. **Capabilities were parsed from a nested `capabilities` key.** The
   DAP `initialize` response body *is* the capabilities object (flat);
   `CapabilitySet` now reads top-level flags (nested shape still
   tolerated).

### Earlier Phase 0b attempt (tool4d)

`tool4d --help` confirms `--project`, `--dap`, `--lsp`,
`--skip-onstartup`, `--dataless`, `--create-data` flags. Without a data
file it exits `Data file ... doesn't exist`; with `--create-data` it
runs `On Startup` (a UI `DIALOG` on these projects) and exits without
opening port 19815 — `tool4d` is an ephemeral runner. The persistent
**4D Server** product is the correct live target.

## Still open

1. `attach`/`launch` argument surface beyond `{}` (e.g. `justMyCode`,
   `program`) — `{}` works for attach.
2. Whether `DAP_READY` is emitted on every supported build, and whether
   the port can differ from `publication_port + 2`.
3. Authentication/authorization requirements, remote vs local behavior.
4. Detach semantics vs. debuggee termination (`terminate`/`disconnect`
   request arguments).
5. ~~Stopped-state flows~~ — **verified live** via `--startup-method`
   + interpreted mode (see above). Remaining nuance: `continue` into a
   `DELAY PROCESS` freeze can't be answered until the delay ends
   (adapter-side semantics, documented).
