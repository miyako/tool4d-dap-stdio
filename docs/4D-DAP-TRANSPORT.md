# 4D DAP Transport — Reconnaissance Status

**Status: PARTIALLY VERIFIED (static analysis, Phase 0a).** The primary
transport — TCP with standard DAP `Content-Length` framing on port 19815 —
is now confirmed from the official `4d-debugger` VS Code extension
(`4d.4d-debugger-0.0.3`, `dist/extension.js`). Live wire capture against a
running 4D Server is still pending (Phase 0b).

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

## Live verification attempt (Phase 0b, partial)

`4d-debugger launch` was exercised against the locally installed
`tool4d` (4D 21 R5) and the `4d-demo-coffee-roastery-ai` /
`4d-demo-calibra-ai` projects:

- `tool4d --help` confirms `--project`, `--dap`, `--lsp`,
  `--skip-onstartup`, `--dataless`, `--create-data` flags.
- Without a data file, tool4d exits with
  `Data file ... doesn't exist` — `--create-data` or `-d` is required
  for these projects.
- With `--create-data`, tool4d builds indexes and runs `On Startup`,
  which opens a UI `DIALOG`; headless tool4d then exits (code 0) without
  ever opening port 19815 or printing `DAP_READY`. `--skip-onstartup`
  also exits immediately on these projects.
- Conclusion so far: `tool4d` appears to be an ephemeral application
  runner — it stays alive only while the project has resident work.
  Live DAP verification likely needs either a project that remains
  resident (console/service-style, or a startup method that blocks) or
  the separate **4D Server** product, which is a persistent service.
  This is a project-selection issue, not a transport issue.

## Still open (needs live capture, Phase 0b)

1. Exact DAP `attach`/`launch` arguments the 4D server expects
   (`program`? project path? method name?).
2. Whether `DAP_READY` is emitted on every supported build, and whether
   the port can differ from `publication_port + 2`.
3. Authentication/authorization requirements, remote vs local behavior.
4. Ownership detection: how an already-attached IDE debugger is reported
   (does the server reject a second client?).
5. Detach semantics: is the local debugger restored after a remote session?
6. Envelope needs: whether any `DAP`-field wrapping exists on this
   transport at all (current evidence says plain DAP).

## Next verification step

Run `4d-debugger attach --port 19815` against a live 4D Server started
with `--dap`, and `4d-debugger launch --executable <4D Server>
--project <app>.4DProject`. Record sanitized transcripts under
`tests/fixtures/` once captured, then update `docs/DAP-COMPATIBILITY.md`.
