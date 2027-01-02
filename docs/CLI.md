# CLI Reference

`4d-debugger [OPTIONS] <COMMAND>` — exit codes per DESIGN.md §10.2.

## Global options

```
-c, --config <PATH>        Configuration file
-s, --session <ID>         Existing debugger session
    --host <HOST>          Debugger host (default 127.0.0.1)
    --port <PORT>          Explicit debugger port
    --server-port <PORT>   4D application server port (provisional)
    --transport <T>        tcp | tcp-lines | websocket | stdio
    --envelope <E>         raw | dap-field | auto
-t, --timeout <DURATION>   Request timeout (e.g. 30s)
-f, --format <FORMAT>      text | json
-q, --quiet                Suppress non-result output
-v, --verbose              Verbose diagnostics (stderr)
    --log-level <LEVEL>    error|warn|info|debug|trace
    --no-color             Disable colors
    --profile <PROFILE>    read-only | inspect | debug | full-control
```

`--port` takes precedence over `--server-port`. Stdout is machine-readable
in `--format json`; diagnostics go to stderr.

## Commands

### Session lifecycle

```sh
4d-debugger attach --host 127.0.0.1 --port 19815
4d-debugger attach --url ws://127.0.0.1:19815/dap
4d-debugger launch --executable "/path/to/4D Server" \
    --project /path/to/App.4DProject [--arg <extra-4d-arg>]
4d-debugger status [--session dbg_...]
4d-debugger capabilities
4d-debugger disconnect
```

`launch` defaults to the `tcp` transport, which implements the confirmed
4D flow: spawn `<server> --project <path> --dap`, wait for `DAP_READY`
(or the port accepting connections), then attach over Content-Length
DAP on port 19815 (or `publication_port + 2` from the project's
`settings.4DSettings`; `--port` overrides). `--transport stdio` keeps
the pipe-based DAP launch for adapters that speak DAP on stdio.
`websocket` launch remains unsupported.

The process id is in `target.pid`: `disconnect` leaves the server running.
If the launch fails, the bridge stops the process it started and gives its
id in `error.details`.

### Breakpoints

```sh
4d-debugger breakpoints set --file Sources/Methods/Calc.4dm --line 42 --line 57 \
    [--condition EXPR] [--hit-condition EXPR] [--log-message TEXT]
4d-debugger breakpoints list
4d-debugger breakpoints remove --file F --line 42
4d-debugger breakpoints clear [--file F]
```

`set` replaces the breakpoint set for that source per DAP semantics.

### Execution control

```sh
4d-debugger execution continue [--thread N] [--wait --timeout 30s]
4d-debugger execution pause [--thread N]
4d-debugger execution step-over|step-into|step-out [--thread N] [--wait]
```

`--wait` blocks until the next `stopped` event; it never reports a stop
merely because the control request was accepted. Without `--thread`, a
command resumes the thread that is stopped; if none is, it fails with
`SESSION_NOT_STOPPED`. `pause` does not work on 4D Server 21.2, see
[DAP-COMPATIBILITY.md](DAP-COMPATIBILITY.md#known-4d-limits).

### Inspection (requires a stopped session)

```sh
4d-debugger inspect threads
4d-debugger inspect stack [--thread N]
4d-debugger inspect scopes --frame 12
4d-debugger inspect variables --reference 87 [--start 0 --count 100]
4d-debugger inspect evaluate --expression "$total" [--frame N] [--context watch|repl|hover]
```

Evaluation may execute code in the debuggee; it is policy-gated
(`security.allow_evaluate`). Results may carry a `warnings` array, for
example when 4D returned an empty result that does not show whether the
expression was valid.

### Events and waits

```sh
4d-debugger events [--after N] [--event stopped] [--limit 100] [--follow]
4d-debugger wait --event stopped --timeout 30s [--after N]
4d-debugger snapshot
```

`wait --event stopped` returns the current stop at once if the session is
already stopped, so it can follow a trigger such as `inspect evaluate` or
`execution continue`. Pass `--after <event_id>` to wait for a newer stop.
Other events are waited for from the time of the call.

`--follow` streams events continuously (JSONL in `--format json`).

### Daemon and diagnostics

```sh
4d-debugger daemon status|start|stop
4d-debugger doctor [--executable PATH]
4d-debugger serve [--http 127.0.0.1:19816]   # foreground daemon (+ HTTP API)
```

`serve --http` additionally exposes the HTTP/SSE API (§14): `/health`,
`/sessions` CRUD, `/capabilities`, `/breakpoints`, `/threads`, `/stack`,
`/scopes`, `/variables`, `/evaluate`, execution controls, and
`/sessions/{id}/events` (SSE). Loopback-only unless
`security.allow_remote_hosts` is set. Equivalent config:
`[service] http_bind = "127.0.0.1:19816"`.

Session commands auto-start the daemon when needed. If the daemon dies, its
in-memory sessions are reported lost — there is no silent reconnect.

### Scenarios

```sh
4d-debugger scenario validate ./scenario.json
4d-debugger scenario run ./scenario.json --format json
```

If a step fails, the run stops there: `ok` is `false`, `error` holds the
step's error code, the exit code is not zero, and `data.steps` still holds
the results so far. A server that the scenario launched is left running;
its process id is `data.pid`.

### MCP / proxy

```sh
4d-debugger mcp              # stdio MCP server
4d-debugger proxy --listen 127.0.0.1:19816   # optional DAP proxy
```

The proxy accepts standard DAP clients (Content-Length framing) on a
loopback TCP endpoint and forwards supported requests to the
daemon-owned session, streaming events back as DAP events. Global
`--host`/`--port`/`--session` flags supply defaults for `attach`;
`initialize` and `configurationDone` are answered locally.
