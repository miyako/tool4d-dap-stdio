# Contributing

## Setup

```sh
cargo build
cargo test
```

Rust stable (edition 2024). No external services required; tests use
in-memory fake adapters and temp daemon state dirs.

## Conventions

- Stable JSON contracts: additive changes only within a major version;
  error codes and exit codes are part of the public API.
- Stdout stays machine-readable in JSON/JSONL modes; diagnostics → stderr.
- The 4D transport is unverified — do not hard-code envelope/port
  assumptions; extend `EnvelopeMode`/transports behind the `Transport`
  trait and record evidence in `docs/4D-DAP-TRANSPORT.md`.
- New DAP requests belong in `src/dap/` + `src/core/session.rs`; new
  front ends must call the same daemon RPC, never a second DAP client.

## Testing

- `tests/dap_client.rs`, `tests/session.rs` — fake adapter over duplex
  streams.
- `tests/envelope.rs` — wire-format hypotheses.
- `tests/daemon.rs` — real daemon lifecycle over IPC (uses
  `FOURD_DEBUGGER_STATE_DIR`/`FOURD_DEBUGGER_DAEMON_EXE`).
- `tests/scenario.rs` — scenario schema validation.

Real-4D integration tests are pending Phase 0 transport evidence.
