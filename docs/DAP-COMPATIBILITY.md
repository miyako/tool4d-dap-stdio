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
| 4D Server | 21.2 | macOS | verified | verified | tcp/Content-Length | `initialize`, `attach`, `configurationDone`, `setBreakpoints` (verified + hit), `breakpoints remove`/`clear`, `threads`, `stackTrace` (multi-frame), `scopes`, `variables`, `evaluate` (running + stopped), `next`, `stepIn` (cross-method), `stepOut` (cross-method), `continue`, `disconnect`; events: `initialized`, `stopped` (generation tracked) | `continue` into `DELAY PROCESS` can't be answered until the freeze ends; stale `variablesReference`s hang (per-generation, as designed); stopped thread absent from `threads`; bp on a call-assignment line didn't bind (inner-call bp used instead); method line table reserves up to 2 header lines — bridge auto-offsets `.4dm` breakpoint lines (0/1/2 by header); no `continued` event — bridge marks running on successful resume; `evaluate` needs `frameId` while stopped — bridge defaults to top frame | live session, coffee-roastery demo + temporary startup methods |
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
matrix above). Still unverified live: `pause`,
`setExceptionBreakpoints`, `setFunctionBreakpoints`, `terminate`,
`restart`, and the `continued`/`output`/`thread`/`terminated`/`exited`
events. Unsupported operations surface as DAP errors or
`CAPABILITY_UNSUPPORTED`.
