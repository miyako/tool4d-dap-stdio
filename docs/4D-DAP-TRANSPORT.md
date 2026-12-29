# 4D DAP Transport — Reconnaissance Status

**Status: UNVERIFIED.** This document records what is implemented, what is
hypothesized, and what Phase 0 evidence is still required before the
transport can be treated as stable (DESIGN.md §4.3–4.4, §22).

## What is implemented

The transport layer (`src/transport/`) is an adapter trait plus three
concrete transports covering the competing hypotheses from the Phase-0
checklist:

| Transport | Wire format | Status |
|---|---|---|
| `websocket` | WebSocket text/binary frames → envelope decode → DAP | Implemented, endpoint path/envelope unverified |
| `tcp` | TCP stream, newline-delimited JSON → envelope decode → DAP | Implemented (hypothesis: raw TCP DAP) |
| `stdio` | Child process stdin/stdout, newline-delimited JSON | Implemented (hypothesis: `--dap` speaks DAP over pipes) |

Envelope modes (`--envelope`):

- `raw` — each frame/line is a bare DAP JSON message.
- `dap-field` — each frame is an envelope object carrying the DAP message
  in a `DAP` field (object or JSON string), e.g.
  `{"DAP": "{...}", "channelId": 0}`. `channelId` is parsed past but not
  yet used for routing.
- `auto` — bare DAP if it looks like one (`seq`+`type` present), else try
  the `DAP` field.

## Open questions (must be resolved with captured traffic)

1. Exact WebSocket URL/path exposed by `--dap` (if any).
2. Whether the debugger port derives from the application server port, and
   how. **The CLI currently uses `--port`, falling back to
   `--server-port` verbatim — this is provisional, not a verified
   relationship.**
3. Exact envelope schema: location/type of the `DAP` discriminator,
   `channelId` allocation/scope/retirement.
4. Whether `DAP_READY` on stdout is a stable readiness contract.
5. Authentication/authorization requirements, remote vs local behavior.
6. Ownership detection: how an already-attached IDE debugger is reported.
7. Product/version differences between `4D`, `4D Server`, `tool4d`.
8. Detach semantics: is the local debugger restored after a remote session?

## How to produce the missing evidence

1. Run the official `4D-Debugger-VSCode` extension against a real 4D
   instance and capture traffic (Proxyman/mitmproxy for WebSocket, or
   `tcpdump`/`nc` for raw TCP).
2. Test each hypothesis separately with `--transport`/`--envelope`:
   - raw TCP DAP: `4d-debugger attach --transport tcp --port <p>`
   - WebSocket: `4d-debugger attach --transport websocket --port <p> [--path /dap]`
   - stdio: `4d-debugger launch --executable <tool4d> --dap`
3. Record sanitized transcripts under `tests/fixtures/` once captured.

## Compatibility notes

No real-server compatibility claims are made yet. `docs/DAP-COMPATIBILITY.md`
should be filled in only with repeatable test evidence per §18.5.
