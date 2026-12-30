# tool4d-dap-stdio (`4d-debugger`)

`4d-debugger` is a standalone bridge that makes the **4D Remote Debugger**
accessible to coding agents and automation through structured, predictable
interfaces — a persistent local daemon, a CLI, an MCP server, and a
declarative scenario runner. It is a DAP client plus a 4D-specific transport
adapter; it does **not** reimplement the 4D runtime or debugger.

See [DESIGN.md](DESIGN.md) for the full implementation specification.

## Status

**v0.1.0 — protocol core + confirmed transport.** The DAP client,
transport adapters, session state machine, event broker, daemon +
versioned IPC, CLI, doctor, scenario validation/execution, stdio MCP
server, and optional local DAP proxy are implemented and tested against
a fake adapter.

Phase-0 analysis of the official `4d-debugger` VS Code extension
confirmed the real transport: **TCP with standard DAP `Content-Length`
framing on port 19815** (`publication_port + 2` from the project's
`settings.4DSettings`), launched via `<4D Server> --project <path>
--dap` with a `DAP_READY` stdout marker. Verified live against
**4D Server 21.2** — launch, attach, verified breakpoints, threads, and
capability negotiation all return real adapter data. See
[docs/4D-DAP-TRANSPORT.md](docs/4D-DAP-TRANSPORT.md).

## Subcommands

- `attach` / `launch` — connect to or spawn a debug target
- `status`, `capabilities`, `disconnect`
- `breakpoints set|list|remove|clear`
- `execution continue|pause|step-over|step-into|step-out` (`--wait` supported)
- `inspect threads|stack|scopes|variables|evaluate`
- `events`, `wait`, `snapshot`
- `daemon status|start|stop`, `doctor`
- `scenario validate|run`
- `mcp` (stdio MCP server), `serve` (foreground daemon)

Run `4d-debugger --help` for the full interface. Every session command
returns a stable JSON envelope (`--format json`) with documented exit
codes.

## Requirements

The binary is self-contained (no Python/Node runtime needed). Debugging
requires a 4D executable (`4D`, `4D Server`, or `tool4d`) that supports the
target transport; `4d-debugger doctor` reports what it finds.

## Building

```sh
cargo build --release
cargo test
```

## License

MIT — see [LICENSE](LICENSE).
