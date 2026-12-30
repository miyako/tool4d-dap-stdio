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
| 4D Server | 21.2 | macOS | verified | verified | tcp/Content-Length | `initialize`, `attach`, `configurationDone`, `setBreakpoints` (verified), `threads`, `disconnect`; events: `initialized` | stopped-state requests not yet exercised against running project code | live session, coffee-roastery demo |
| 4D | — | macOS | pending | pending | tcp/Content-Length (expected) | none yet | same transport expected; unverified | — |
| tool4d | 21 R5 | macOS | n/a | n/a | n/a | none | ephemeral runner — exits before opening the DAP port on UI-dialog projects | Phase 0b attempt |

## Implemented DAP surface (client side)

Requests: `initialize`, `attach`, `launch`, `disconnect`,
`setBreakpoints`, `setExceptionBreakpoints`, `configurationDone`,
`threads`, `stackTrace`, `scopes`, `variables`, `evaluate`, `continue`,
`pause`, `next`, `stepIn`, `stepOut`.

Events consumed: `initialized`, `stopped`, `continued`, `output`,
`breakpoint`, `thread`, `terminated`, `exited` (all brokered verbatim).

Whether the 4D adapter implements each request/event is exactly what
Phase 0 must establish. Unsupported operations surface as DAP errors or
`CAPABILITY_UNSUPPORTED`.
