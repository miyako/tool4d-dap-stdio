# DAP Compatibility

Capability negotiation at runtime is authoritative (DESIGN.md §18.5). This
matrix is filled only with repeatable test evidence — currently **no real
4D server has been tested**, so all entries are pending Phase 0/1.

| 4D product | Version | OS | launch | attach | transport | verified requests/events | limitations | evidence |
|---|---|---|---|---|---|---|---|---|
| 4D | — | macOS | pending | pending | pending | none yet | transport unverified | — |
| 4D Server | — | macOS | pending | pending | pending | none yet | transport unverified | — |
| tool4d | — | macOS | pending | pending | pending | none yet | `--dap` stdio hypothesis unverified | — |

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
