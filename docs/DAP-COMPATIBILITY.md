# DAP Compatibility

Capability negotiation at runtime is authoritative (DESIGN.md §18.5). This
matrix is filled only with repeatable test evidence.

Transport (confirmed live, Phase 0b): TCP + standard DAP `Content-Length`
framing, default port 19815 (`publication_port + 2` from
`settings.4DSettings`), launched via `<4D Server> --project <path>
--dap`, readiness marker `DAP_READY` on stdout, minimum 4D 20R8. See
[4D-DAP-TRANSPORT.md](4D-DAP-TRANSPORT.md).

| 4D product | Version | OS | launch | attach | transport | verified requests/events | limitations | evidence |
|---|---|---|---|---|---|---|---|---|
| 4D Server | 21.2 | macOS | verified | verified | tcp/Content-Length | `initialize`, `attach`, `configurationDone`, `setBreakpoints` (verified + hit), `breakpoints remove`/`clear`, `threads`, `stackTrace` (multi-frame), `scopes`, `variables`, `evaluate` (running + stopped), `next`, `stepIn` (cross-method), `stepOut` (cross-method), `continue`, `disconnect`; events: `initialized`, `stopped` (generation tracked) | `continue` into `DELAY PROCESS` can't be answered until the freeze ends; stale `variablesReference`s hang (per-generation, as designed); stopped thread absent from `threads`; bp on a call-assignment line didn't bind (inner-call bp used instead); adapter counts 2 header lines — bridge auto-offsets `.4dm` breakpoint lines (0 with `//%attributes`, else 2); no `continued` event — bridge marks running on successful resume; `evaluate` needs `frameId` while stopped — bridge defaults to top frame | live session, coffee-roastery demo + temporary startup methods |
| 4D | — | macOS | pending | pending | tcp/Content-Length (expected) | none yet | same transport expected; unverified | — |
| tool4d | 21 R5 | macOS | n/a | n/a | n/a | none | ephemeral runner — exits before opening the DAP port on UI-dialog projects | Phase 0b attempt |

## Implemented DAP surface (client side)

Requests: `initialize`, `attach`, `launch`, `disconnect`,
`setBreakpoints`, `setExceptionBreakpoints`, `configurationDone`,
`threads`, `stackTrace`, `scopes`, `variables`, `evaluate`, `continue`,
`pause`, `next`, `stepIn`, `stepOut`.

Events consumed: `initialized`, `stopped`, `continued`, `output`,
`breakpoint`, `thread`, `terminated`, `exited` (all brokered verbatim).

Phase 0b established most of the core surface on 4D Server 21.2 (see
matrix above). `pause` gets no reply (see below). Still unverified live:
`setExceptionBreakpoints`, `setFunctionBreakpoints`, `terminate`,
`restart`, and the `continued`/`output`/`thread`/`terminated`/`exited`
events. Unsupported operations surface as DAP errors or
`CAPABILITY_UNSUPPORTED`.

## Known 4D limits

Seen on 4D Server 21.2, `--headless`, interpreted, macOS. They come from
4D; the bridge can only warn.

- **Class breakpoints stay.** Replacing or clearing breakpoints of a class
  file does not remove them, so they add up until the server restarts.
  Breakpoints in methods are removed normally. The bridge adds a
  `warnings` entry naming the lines that can still stop (issue #14).
- **`evaluate` hides errors.** While running, every expression gives an
  empty result, valid or not, even `1+1`. While stopped, values are
  returned, but some errors come back as a text value such as
  `"## Error n -10508"` (localized). The bridge warns in both cases.
- **A failed `evaluate` can stop the next method.** 4D keeps the error of
  an expression that failed while running and reports it as an
  `exception` stop on the first line of the next method that runs.
  Continue past it; the method itself is not at fault.
- **`pause` does not work.** 4D never answers it, and `stackTrace` then
  times out too. Disconnect and attach again to recover. Use a breakpoint
  instead.
- **The first handshake can be refused.** 4D opens the port slightly
  before it accepts a debugger. `launch` tries again by itself; after an
  `attach` right after starting a server, repeat the command.
- **The server ignores a plain stop signal** (`SIGTERM`) for longer than
  the 5 seconds the bridge allows after a failed launch; it is then killed.
