# DAP Compatibility

Capability negotiation at runtime is authoritative (DESIGN.md §18.5). This
matrix is filled only with repeatable test evidence — **no live 4D server
session has been captured yet**, so all entries remain pending Phase 0b.

Transport (confirmed via the official `4d-debugger` VS Code extension,
static analysis): TCP + standard DAP `Content-Length` framing, default
port 19815 (`publication_port + 2` from `settings.4DSettings`), launched
via `<4D Server> --project <path> --dap`, readiness marker `DAP_READY`
on stdout, minimum 4D 20R8. See
[4D-DAP-TRANSPORT.md](4D-DAP-TRANSPORT.md).

| 4D product | Version | OS | launch | attach | transport | verified requests/events | limitations | evidence |
|---|---|---|---|---|---|---|---|---|
| 4D | — | macOS | pending | pending | tcp/Content-Length (expected) | none yet | live capture pending | extension static analysis |
| 4D Server | ≥20R8 expected | macOS | pending | pending | tcp/Content-Length (expected) | none yet | live capture pending | extension static analysis |
| tool4d | — | macOS | pending | pending | pending | none yet | `--dap` flag behavior unverified | — |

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
