# Configuration

Precedence (highest first): CLI args → environment → project config →
user config → defaults.

## Files

- Project: `.4d/debugger.toml` (current directory)
- User: `~/Library/Application Support/4d-debugger/config.toml` (macOS),
  `$XDG_CONFIG_HOME/4d-debugger/config.toml` or `~/.config/...` (Linux),
  `%APPDATA%\4d-debugger\config.toml` (Windows)
- Explicit: `--config <path>` or `FOURD_DEBUGGER_CONFIG`

```toml
[connection]
host = "127.0.0.1"
port = 19815            # explicit debugger port
# server_port = 19814   # 4D app server port (provisional derivation)
timeout_ms = 15000
envelope = "auto"       # raw | dap-field | auto
transport = "tcp"       # tcp (Content-Length DAP, confirmed) | tcp-lines | websocket | stdio

[process]
startup_timeout_ms = 60000
preserve_process_on_disconnect = true

[output]
format = "text"         # text | json
color = "auto"

[security]
allow_evaluate = true
allow_process_launch = true
allow_remote_hosts = false

[permissions]
# Daemon-side ceiling: read-only | inspect | debug | full-control.
# Clients may request a lower profile via --profile / IPC `profile`,
# never a higher one.
profile = "full-control"

[audit]
enabled = true
# path = ""               # default: <state dir>/audit.jsonl

[service]
# Optional HTTP/SSE API bind address (loopback only by default).
# http_bind = "127.0.0.1:19816"

[[source_mappings]]
remote = "/server/work/Project"
local = "/Users/me/work/Project"
```

Source mappings (§16.2) translate paths both ways at the daemon boundary:
local paths in `breakpoints.set`/`breakpoints.remove` are converted to
remote paths before reaching the adapter, and adapter-reported paths in
breakpoint listings and stack traces gain a `localPath` field alongside
the original `source`/`path` (which is preserved verbatim). The most
specific (longest) remote prefix wins; matching is separator- and
case-insensitive on macOS/Windows.

## Environment variables

`FOURD_DEBUGGER_HOST`, `FOURD_DEBUGGER_PORT`, `FOURD_DEBUGGER_SERVER_PORT`,
`FOURD_DEBUGGER_TIMEOUT`, `FOURD_DEBUGGER_LOG_LEVEL`,
`FOURD_DEBUGGER_PERMISSION_PROFILE`, `FOURD_DEBUGGER_AUDIT`,
`FOURD_DEBUGGER_CONFIG`, `FOURD_DEBUGGER_STATE_DIR` (daemon state dir,
tests/packaging), `FOURD_DEBUGGER_DAEMON_EXE` (auto-start override).

Note: the daemon reads its config at `serve` start. Profile/security
changes require `4d-debugger daemon stop` then a fresh auto-start.

## Daemon state

The daemon writes `daemon.json` (pid, instance id, endpoint, protocol
version, capability token) next to its socket with `0600` permissions.
Stale identity records are detected by PID liveness and discarded (§8.7).

## Validation

Port ranges, mutually exclusive host settings, transport/envelope names,
and the remote-host policy are validated before any connection or process
launch. Secret values are never logged.
