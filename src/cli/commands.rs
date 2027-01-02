use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};

use super::output::{self, Envelope};
use crate::config::Config;
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::daemon::ipc::DaemonClient;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "4d-debugger", version = VERSION, about = "Agent-friendly bridge to the 4D Remote Debugger")]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct GlobalArgs {
    /// Configuration file
    #[arg(short = 'c', long = "config", global = true)]
    pub config: Option<PathBuf>,

    /// Existing debugger session id
    #[arg(short = 's', long = "session", global = true)]
    pub session: Option<String>,

    /// Debugger host
    #[arg(long = "host", global = true)]
    pub host: Option<String>,

    /// Explicit debugger port
    #[arg(long = "port", global = true)]
    pub port: Option<u16>,

    /// 4D application server port (debugger port derivation is provisional)
    #[arg(long = "server-port", global = true)]
    pub server_port: Option<u16>,

    /// Transport: tcp | tcp-lines | websocket | stdio
    #[arg(long = "transport", global = true)]
    pub transport: Option<String>,

    /// Wire envelope: raw | dap-field | auto
    #[arg(long = "envelope", global = true)]
    pub envelope: Option<String>,

    /// Request timeout
    #[arg(short = 't', long = "timeout", global = true)]
    pub timeout: Option<String>,

    /// Output format: text | json
    #[arg(short = 'f', long = "format", global = true, default_value = "text")]
    pub format: String,

    /// Suppress non-result output
    #[arg(short = 'q', long = "quiet", global = true)]
    pub quiet: bool,

    /// Verbose diagnostics
    #[arg(short = 'v', long = "verbose", global = true)]
    pub verbose: bool,

    /// Log level
    #[arg(long = "log-level", global = true)]
    pub log_level: Option<String>,

    /// Disable terminal colors
    #[arg(long = "no-color", global = true)]
    pub no_color: bool,

    /// Requested permission profile: read-only | inspect | debug | full-control
    #[arg(long = "profile", global = true)]
    pub profile: Option<String>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Print version information
    Version,
    /// Environment and target diagnostics
    Doctor {
        /// Explicit executable to inspect
        #[arg(long)]
        executable: Option<String>,
    },
    /// Manage the local daemon
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Declarative scenario workflows
    Scenario {
        #[command(subcommand)]
        action: ScenarioAction,
    },
    /// Launch a 4D executable with DAP enabled
    Launch {
        /// Executable path (required)
        #[arg(long)]
        executable: String,
        /// Project path (passed through to the target)
        #[arg(long)]
        project: Option<String>,
        /// Additional process argument (repeatable)
        #[arg(long = "arg")]
        args: Vec<String>,
        /// Environment variable KEY=VALUE (repeatable)
        #[arg(long = "env")]
        env: Vec<String>,
        /// Working directory
        #[arg(long)]
        working_directory: Option<PathBuf>,
        /// Add --dap unless already present
        #[arg(long, default_value_t = true)]
        dap: bool,
        /// DAP command after initialize: attach | launch
        #[arg(long, default_value = "attach")]
        dap_command: String,
        /// Extra DAP establish arguments as JSON
        #[arg(long)]
        establish: Option<String>,
        /// Startup timeout
        #[arg(long, default_value = "60s")]
        startup_timeout: String,
    },
    /// Attach to a running debugger endpoint
    Attach {
        /// Full ws:// URL (overrides host/port)
        #[arg(long)]
        url: Option<String>,
        /// WebSocket path
        #[arg(long, default_value = "/")]
        path: String,
        /// DAP attach arguments as JSON
        #[arg(long)]
        attach: Option<String>,
        /// Target kind hint: 4d | 4d-server | tool4d
        #[arg(long)]
        kind: Option<String>,
    },
    /// Disconnect the session (does not terminate the debuggee)
    Disconnect,
    /// Session status
    Status,
    /// Negotiated DAP capabilities
    Capabilities,
    /// Breakpoint management
    #[command(subcommand)]
    Breakpoints(BreakpointAction),
    /// Execution control
    #[command(subcommand)]
    Execution(ExecutionAction),
    /// State inspection
    #[command(subcommand)]
    Inspect(InspectAction),
    /// Recent debugger events
    Events {
        /// Follow new events
        #[arg(long)]
        follow: bool,
        /// Only events after this id
        #[arg(long)]
        after: Option<u64>,
        /// Filter by event kind
        #[arg(long = "event")]
        event: Option<String>,
        /// Max events to return
        #[arg(long, default_value = "100")]
        limit: usize,
    },
    /// Wait for a debugger event
    Wait {
        /// Event kind to wait for (stopped, terminated, ...)
        #[arg(long = "event", default_value = "stopped")]
        event: String,
        /// Timeout duration (e.g. 30s)
        #[arg(long, default_value = "30s")]
        timeout: String,
        /// Only events after this id
        #[arg(long)]
        after: Option<u64>,
    },
    /// Composite snapshot of the current stop
    Snapshot,
    /// Run the MCP server on stdio
    Mcp,
    /// Run the daemon in the foreground
    Serve {
        /// Also serve the HTTP/SSE API on this address (loopback only)
        #[arg(long)]
        http: Option<String>,
    },
    /// Run the optional local DAP proxy (Content-Length framing over TCP)
    Proxy {
        /// Listen address (loopback only)
        #[arg(long, default_value = "127.0.0.1:19816")]
        listen: String,
    },
}

#[derive(Subcommand)]
pub enum DaemonAction {
    /// Show daemon status
    Status,
    /// Start the daemon
    Start,
    /// Stop the daemon
    Stop,
}

#[derive(Subcommand)]
pub enum ScenarioAction {
    /// Validate a scenario file without connecting
    Validate { file: PathBuf },
    /// Execute a scenario file
    Run { file: PathBuf },
}

#[derive(Subcommand)]
pub enum BreakpointAction {
    /// Set breakpoints for a source file
    Set {
        /// Source file path
        #[arg(long)]
        file: String,
        /// Line numbers (repeatable)
        #[arg(long)]
        line: Vec<u32>,
        /// Breakpoint condition
        #[arg(long)]
        condition: Option<String>,
        /// Hit condition
        #[arg(long)]
        hit_condition: Option<String>,
        /// Log message
        #[arg(long)]
        log_message: Option<String>,
    },
    /// List verified breakpoints
    List,
    /// Remove breakpoints by line
    Remove {
        /// Source file path
        #[arg(long)]
        file: String,
        /// Line numbers to remove (repeatable)
        #[arg(long)]
        line: Vec<u32>,
    },
    /// Clear breakpoints (optionally for one source)
    Clear {
        /// Source file path
        #[arg(long)]
        file: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ExecutionAction {
    /// Continue execution
    Continue {
        /// Thread id
        #[arg(long)]
        thread: Option<i64>,
        /// Wait for the next stop
        #[arg(long)]
        wait: bool,
        /// Wait timeout
        #[arg(long, default_value = "30s")]
        timeout: String,
    },
    /// Pause execution
    Pause {
        /// Thread id
        #[arg(long)]
        thread: Option<i64>,
    },
    /// Step over
    StepOver {
        /// Thread id (defaults to stopped thread)
        #[arg(long)]
        thread: Option<i64>,
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value = "30s")]
        timeout: String,
    },
    /// Step into
    StepInto {
        #[arg(long)]
        thread: Option<i64>,
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value = "30s")]
        timeout: String,
    },
    /// Step out
    StepOut {
        #[arg(long)]
        thread: Option<i64>,
        #[arg(long)]
        wait: bool,
        #[arg(long, default_value = "30s")]
        timeout: String,
    },
}

#[derive(Subcommand)]
pub enum InspectAction {
    /// List threads
    Threads,
    /// Stack trace
    Stack {
        /// Thread id (defaults to stopped thread)
        #[arg(long)]
        thread: Option<i64>,
    },
    /// Scopes for a frame
    Scopes {
        /// Frame id
        #[arg(long)]
        frame: i64,
    },
    /// Variables for a reference
    Variables {
        /// variablesReference
        #[arg(long)]
        reference: i64,
        #[arg(long)]
        start: Option<i64>,
        #[arg(long)]
        count: Option<i64>,
    },
    /// Evaluate an expression
    Evaluate {
        /// Expression to evaluate
        #[arg(long)]
        expression: String,
        /// Frame id
        #[arg(long)]
        frame: Option<i64>,
        /// Context: watch | repl | hover
        #[arg(long)]
        context: Option<String>,
    },
}

/// Entry point: returns the process exit code.
pub fn run(args: impl IntoIterator<Item = std::ffi::OsString>) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            // clap already printed help/error; propagate its exit code
            // (0 for --help/--version, 2 for usage errors).
            let code = e.exit_code();
            let _ = e.print();
            return code;
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("failed to start runtime: {e}");
            return 1;
        }
    };
    runtime.block_on(async_main(cli))
}

async fn async_main(cli: Cli) -> i32 {
    init_logging(&cli.global);

    // Commands that don't need config short-circuit first.
    if let Command::Version = &cli.command {
        println!("4d-debugger {VERSION}");
        return 0;
    }

    let config = match crate::config::load(cli.global.config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            let env = Envelope::err("config", None, &e);
            return output::render(&env, &cli.global.format, cli.global.quiet);
        }
    };
    let mut config = apply_global_overrides(config, &cli.global);

    match &cli.command {
        Command::Serve { http } => {
            if let Some(addr) = http {
                config.service.http_bind = Some(addr.clone());
            }
            return match crate::daemon::server::serve(config).await {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    e.code.exit_code()
                }
            };
        }
        Command::Mcp => {
            return match crate::mcp::run_mcp_stdio().await {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("mcp: {e}");
                    e.code.exit_code()
                }
            };
        }
        _ => {}
    }

    if let Command::Doctor { executable } = &cli.command {
        return doctor_command(&cli, &config, executable.as_deref()).await;
    }

    let command_name = command_label(&cli.command);
    if let Command::Scenario {
        action: ScenarioAction::Run { file },
    } = &cli.command
    {
        let envelope = match run_scenario_file(file, &cli).await {
            Ok(result) => scenario_envelope(command_name, result),
            Err(e) => Envelope::err(command_name, None, &e),
        };
        return output::render(&envelope, &cli.global.format, cli.global.quiet);
    }
    let result = dispatch(&cli, &config, command_name).await;
    let (envelope, exit_hint) = match result {
        Ok((data, session_id)) => (Envelope::ok(command_name, session_id, data), 0),
        Err(e) => (Envelope::err(command_name, None, &e), e.code.exit_code()),
    };
    let code = output::render(&envelope, &cli.global.format, cli.global.quiet);
    if code == 0 { exit_hint } else { code }
}

fn init_logging(global: &GlobalArgs) {
    let level = global
        .log_level
        .clone()
        .or_else(|| std::env::var("FOURD_DEBUGGER_LOG_LEVEL").ok())
        .unwrap_or_else(|| {
            if global.verbose {
                "debug".into()
            } else {
                "warn".into()
            }
        });
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_new(&level)
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(!global.no_color)
        .init();
}

fn apply_global_overrides(mut config: Config, global: &GlobalArgs) -> Config {
    if let Some(h) = &global.host {
        config.connection.host = h.clone();
    }
    if let Some(p) = global.port {
        config.connection.port = Some(p);
    }
    if let Some(p) = global.server_port {
        config.connection.server_port = Some(p);
    }
    if let Some(t) = &global.transport {
        config.connection.transport = t.clone();
    }
    if let Some(e) = &global.envelope {
        config.connection.envelope = e.clone();
    }
    if let Some(t) = &global.timeout
        && let Some(ms) = parse_duration_ms(t)
    {
        config.connection.timeout_ms = ms;
    }
    config
}

fn parse_duration_ms(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(num) = s.strip_suffix("ms") {
        return num.parse().ok();
    }
    if let Some(num) = s.strip_suffix('s') {
        return num.parse::<f64>().ok().map(|v| (v * 1000.0) as u64);
    }
    s.parse().ok()
}

fn command_label(cmd: &Command) -> &'static str {
    match cmd {
        Command::Version => "version",
        Command::Doctor { .. } => "doctor",
        Command::Daemon { .. } => "daemon",
        Command::Scenario { .. } => "scenario",
        Command::Launch { .. } => "launch",
        Command::Attach { .. } => "attach",
        Command::Disconnect => "disconnect",
        Command::Status => "status",
        Command::Capabilities => "capabilities",
        Command::Breakpoints(_) => "breakpoints",
        Command::Execution(_) => "execution",
        Command::Inspect(_) => "inspect",
        Command::Events { .. } => "events",
        Command::Wait { .. } => "wait",
        Command::Snapshot => "snapshot",
        Command::Mcp => "mcp",
        Command::Serve { .. } => "serve",
        Command::Proxy { .. } => "proxy",
    }
}

async fn dispatch(cli: &Cli, config: &Config, _name: &str) -> Result<(Value, Option<String>)> {
    match &cli.command {
        Command::Daemon { action } => daemon_action(action, cli).await,
        Command::Scenario { action } => scenario_action(action).await,
        Command::Proxy { listen } => {
            crate::proxy::run_proxy(
                listen,
                cli.global.session.clone(),
                cli.global.host.clone(),
                cli.global.port,
            )
            .await?;
            unreachable!("proxy runs until interrupted")
        }
        _ => session_command(cli, config).await,
    }
}

/// `doctor` has its own rendering path: JSON envelope in json mode, a
/// concise human report in text mode.
async fn doctor_command(cli: &Cli, config: &Config, executable: Option<&str>) -> i32 {
    match crate::diagnostics::doctor::run_doctor(config, executable).await {
        Ok(report) => {
            if cli.global.format == "json" {
                let data = serde_json::to_value(&report).unwrap_or(Value::Null);
                let env = Envelope::ok("doctor", None, data);
                output::render(&env, "json", cli.global.quiet)
            } else {
                print!("{}", crate::diagnostics::doctor::render_text(&report));
                0
            }
        }
        Err(e) => {
            let env = Envelope::err("doctor", None, &e);
            output::render(&env, &cli.global.format, cli.global.quiet)
        }
    }
}

async fn daemon_action(action: &DaemonAction, cli: &Cli) -> Result<(Value, Option<String>)> {
    match action {
        DaemonAction::Status => match DaemonClient::connect_existing().await? {
            Some(client) => {
                let ping = client.call("ping", Value::Null).await?;
                Ok((ping, None))
            }
            None => Ok((json!({ "running": false }), None)),
        },
        DaemonAction::Start => {
            let client = daemon_client(cli).await?;
            Ok((
                json!({ "running": true, "instanceId": client.instance_id }),
                None,
            ))
        }
        DaemonAction::Stop => {
            if let Some(client) = DaemonClient::connect_existing().await? {
                client.shutdown().await?;
            }
            Ok((json!({ "stopped": true }), None))
        }
    }
}

async fn scenario_action(action: &ScenarioAction) -> Result<(Value, Option<String>)> {
    match action {
        ScenarioAction::Validate { file } => {
            crate::scenario::validate_text(&read_scenario(file).await?)?;
            Ok((
                json!({ "valid": true, "file": file.display().to_string() }),
                None,
            ))
        }
        ScenarioAction::Run { .. } => unreachable!("handled before dispatch"),
    }
}

async fn read_scenario(file: &std::path::Path) -> Result<String> {
    tokio::fs::read_to_string(file).await.map_err(|e| {
        BridgeError::new(
            ErrorCode::InvalidArgument,
            format!("cannot read {}: {e}", file.display()),
        )
    })
}

async fn run_scenario_file(
    file: &std::path::Path,
    cli: &Cli,
) -> Result<crate::scenario::runner::ScenarioResult> {
    let scenario = crate::scenario::Scenario::parse(&read_scenario(file).await?)?;
    let client = daemon_client(cli).await?;
    crate::scenario::run_scenario(&scenario, &client).await
}

/// A failed step fails the command (issue #13). Unlike other errors, this
/// one keeps `data`: it holds the results of the steps that did run.
fn scenario_envelope(command: &str, result: crate::scenario::runner::ScenarioResult) -> Envelope {
    let data = serde_json::to_value(&result).unwrap_or(Value::Null);
    let mut envelope = match &result.error {
        Some(e) => Envelope::err(command, result.session_id.clone(), e),
        None => Envelope::ok(command, result.session_id.clone(), Value::Null),
    };
    envelope.data = Some(data);
    envelope
}

// ---------- session commands (daemon-backed) ----------

fn session_params(cli: &Cli, _config: &Config) -> Value {
    let mut p = json!({});
    if let Some(s) = &cli.global.session {
        p["sessionId"] = json!(s);
    }
    p
}

fn with_timeout(mut params: Value, cli: &Cli, config: &Config) -> Value {
    if let Some(obj) = params.as_object_mut() {
        obj.entry("timeoutMs".to_string())
            .or_insert(json!(config.connection.timeout_ms));
    }
    let _ = cli;
    params
}

async fn session_command(cli: &Cli, config: &Config) -> Result<(Value, Option<String>)> {
    match &cli.command {
        Command::Attach {
            url,
            path,
            attach,
            kind,
        } => {
            let mut params = json!({
                "transport": cli.global.transport.clone().unwrap_or_else(|| config.connection.transport.clone()),
                "envelope": cli.global.envelope.clone().unwrap_or_else(|| config.connection.envelope.clone()),
                "timeoutMs": config.connection.timeout_ms,
            });
            if let Some(u) = url {
                params["url"] = json!(u);
            } else {
                if let Some(h) = cli
                    .global
                    .host
                    .clone()
                    .or_else(|| Some(config.connection.host.clone()))
                {
                    params["host"] = json!(h);
                }
                if let Some(p) = cli
                    .global
                    .port
                    .or(config.connection.port)
                    .or(config.connection.server_port)
                {
                    params["port"] = json!(p);
                }
                params["path"] = json!(path);
            }
            if let Some(k) = kind {
                params["kind"] = json!(k);
            }
            if let Some(a) = attach {
                params["attach"] = serde_json::from_str(a)
                    .map_err(|e| output::invalid_arg(format!("invalid --attach JSON: {e}")))?;
            }
            let client = daemon_client(cli).await?;
            let data = client.call("session.attach", params).await?;
            let sid = Envelope::session_id_from(&data);
            Ok((data, sid))
        }
        Command::Launch {
            executable,
            project,
            args,
            env,
            working_directory,
            dap,
            dap_command,
            establish,
            startup_timeout: _,
        } => {
            if !config.security.allow_process_launch {
                return Err(BridgeError::new(
                    ErrorCode::ConfigInvalid,
                    "process launch disabled by security policy",
                ));
            }
            let transport = cli
                .global
                .transport
                .clone()
                .unwrap_or_else(|| config.connection.transport.clone());
            let env_map: serde_json::Map<String, Value> = env
                .iter()
                .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), json!(v))))
                .collect();
            let mut params = json!({
                "executable": executable,
                "env": env_map,
                "dapCommand": dap_command,
                "timeoutMs": config.connection.timeout_ms,
            });
            if let Some(cwd) = working_directory {
                params["cwd"] = json!(cwd.display().to_string());
            }
            if let Some(e) = establish {
                params["establish"] = serde_json::from_str(e)
                    .map_err(|e2| output::invalid_arg(format!("invalid --establish JSON: {e2}")))?;
            }
            let client = daemon_client(cli).await?;
            match transport.as_str() {
                // Real 4D flow (Phase 0): spawn `<server> --project <p>
                // --dap`, wait for the TCP DAP listener, attach over
                // Content-Length framing.
                "tcp" | "tcp-lines" => {
                    let project = project.clone().ok_or_else(|| {
                        output::invalid_arg("launch over tcp requires --project <path.4DProject>")
                    })?;
                    params["project"] = json!(project);
                    params["args"] = json!(args);
                    params["transport"] = json!(transport);
                    params["envelope"] = json!(
                        cli.global
                            .envelope
                            .clone()
                            .unwrap_or_else(|| config.connection.envelope.clone())
                    );
                    if let Some(p) = cli.global.port {
                        params["port"] = json!(p);
                    }
                    if let Some(h) = &cli.global.host {
                        params["host"] = json!(h);
                    }
                    let data = client.call("session.launch", params).await?;
                    let sid = Envelope::session_id_from(&data);
                    Ok((data, sid))
                }
                "stdio" => {
                    let mut full_args = args.clone();
                    if let Some(p) = project {
                        full_args.push(p.clone());
                    }
                    params["args"] = json!(full_args);
                    params["dap"] = json!(dap);
                    let data = client.call("session.launch_stdio", params).await?;
                    let sid = Envelope::session_id_from(&data);
                    Ok((data, sid))
                }
                other => Err(BridgeError::new(
                    ErrorCode::CapabilityUnsupported,
                    format!("launch over transport '{other}' is not supported"),
                )),
            }
        }
        Command::Disconnect => rpc_simple(cli, config, "session.disconnect").await,
        Command::Status => rpc_simple(cli, config, "session.status").await,
        Command::Capabilities => rpc_simple(cli, config, "session.capabilities").await,
        Command::Snapshot => rpc_simple(cli, config, "snapshot.get").await,
        Command::Breakpoints(action) => breakpoints_command(cli, config, action).await,
        Command::Execution(action) => execution_command(cli, config, action).await,
        Command::Inspect(action) => inspect_command(cli, config, action).await,
        Command::Events {
            follow,
            after,
            event,
            limit,
        } => events_command(cli, config, *follow, *after, event.clone(), *limit).await,
        Command::Wait {
            event,
            timeout,
            after,
        } => {
            let timeout_ms = parse_duration_ms(timeout).unwrap_or(30_000);
            let mut params = session_params(cli, config);
            params["kind"] = json!(event);
            params["timeoutMs"] = json!(timeout_ms);
            if let Some(a) = after {
                params["after"] = json!(a);
            }
            let client = daemon_client(cli).await?;
            let data = client.call("events.wait", params).await?;
            Ok((data, cli.global.session.clone()))
        }
        _ => unreachable!(),
    }
}

/// Connect to the daemon as the `cli` caller, attaching any requested
/// permission profile (§15.3).
async fn daemon_client(cli: &Cli) -> Result<DaemonClient> {
    Ok(DaemonClient::connect_or_start()
        .await?
        .with_profile(cli.global.profile.clone()))
}

async fn rpc_simple(cli: &Cli, config: &Config, method: &str) -> Result<(Value, Option<String>)> {
    let params = with_timeout(session_params(cli, config), cli, config);
    let client = daemon_client(cli).await?;
    let data = client.call(method, params).await?;
    let sid = Envelope::session_id_from(&data).or_else(|| cli.global.session.clone());
    Ok((data, sid))
}

async fn breakpoints_command(
    cli: &Cli,
    config: &Config,
    action: &BreakpointAction,
) -> Result<(Value, Option<String>)> {
    let client = daemon_client(cli).await?;
    let base = session_params(cli, config);
    let (method, mut params, label) = match action {
        BreakpointAction::Set {
            file,
            line,
            condition,
            hit_condition,
            log_message,
        } => {
            let mut bps = Vec::new();
            for l in line {
                let mut bp = json!({ "line": l });
                if let Some(c) = condition {
                    bp["condition"] = json!(c);
                }
                if let Some(h) = hit_condition {
                    bp["hitCondition"] = json!(h);
                }
                if let Some(m) = log_message {
                    bp["logMessage"] = json!(m);
                }
                bps.push(bp);
            }
            (
                "breakpoints.set",
                json!({ "source": file, "breakpoints": bps }),
                "breakpoints.set",
            )
        }
        BreakpointAction::List => ("breakpoints.list", json!({}), "breakpoints.list"),
        BreakpointAction::Remove { file, line } => (
            "breakpoints.remove",
            json!({ "source": file, "lines": line }),
            "breakpoints.remove",
        ),
        BreakpointAction::Clear { file } => {
            let mut p = json!({});
            if let Some(f) = file {
                p["source"] = json!(f);
            }
            ("breakpoints.clear", p, "breakpoints.clear")
        }
    };
    if let (Some(obj), Some(b)) = (params.as_object_mut(), base.as_object()) {
        for (k, v) in b {
            obj.entry(k.clone()).or_insert(v.clone());
        }
    }
    let data = client.call(method, params).await?;
    let _ = label;
    let sid = Envelope::session_id_from(&data).or_else(|| cli.global.session.clone());
    Ok((data, sid))
}

async fn execution_command(
    cli: &Cli,
    config: &Config,
    action: &ExecutionAction,
) -> Result<(Value, Option<String>)> {
    let client = daemon_client(cli).await?;
    let (method, mut params) = match action {
        ExecutionAction::Continue {
            thread,
            wait,
            timeout,
        } => (
            "execution.continue",
            exec_params(cli, config, *thread, *wait, timeout),
        ),
        ExecutionAction::Pause { thread } => (
            "execution.pause",
            with_thread(session_params(cli, config), *thread),
        ),
        ExecutionAction::StepOver {
            thread,
            wait,
            timeout,
        } => (
            "execution.stepOver",
            exec_params(cli, config, *thread, *wait, timeout),
        ),
        ExecutionAction::StepInto {
            thread,
            wait,
            timeout,
        } => (
            "execution.stepInto",
            exec_params(cli, config, *thread, *wait, timeout),
        ),
        ExecutionAction::StepOut {
            thread,
            wait,
            timeout,
        } => (
            "execution.stepOut",
            exec_params(cli, config, *thread, *wait, timeout),
        ),
    };
    let data = client.call(method, params.clone()).await?;
    let sid = Envelope::session_id_from(&data).or_else(|| cli.global.session.clone());
    let _ = &mut params;
    Ok((data, sid))
}

fn with_thread(mut params: Value, thread: Option<i64>) -> Value {
    if let Some(t) = thread {
        params["threadId"] = json!(t);
    }
    params
}

fn exec_params(
    cli: &Cli,
    config: &Config,
    thread: Option<i64>,
    wait: bool,
    timeout: &str,
) -> Value {
    let mut p = with_thread(session_params(cli, config), thread);
    if wait {
        p["waitForStop"] = json!(true);
        p["timeoutMs"] = json!(parse_duration_ms(timeout).unwrap_or(30_000));
    }
    if p.get("timeoutMs").is_none() {
        p["timeoutMs"] = json!(config.connection.timeout_ms);
    }
    p
}

async fn inspect_command(
    cli: &Cli,
    config: &Config,
    action: &InspectAction,
) -> Result<(Value, Option<String>)> {
    let client = daemon_client(cli).await?;
    let base = session_params(cli, config);
    let (method, mut params) = match action {
        InspectAction::Threads => ("inspect.threads", json!({})),
        InspectAction::Stack { thread } => {
            let mut p = json!({});
            if let Some(t) = thread {
                p["threadId"] = json!(t);
            }
            ("inspect.stack", p)
        }
        InspectAction::Scopes { frame } => ("inspect.scopes", json!({ "frameId": frame })),
        InspectAction::Variables {
            reference,
            start,
            count,
        } => {
            let mut p = json!({ "variablesReference": reference });
            if let Some(s) = start {
                p["start"] = json!(s);
            }
            if let Some(c) = count {
                p["count"] = json!(c);
            }
            ("inspect.variables", p)
        }
        InspectAction::Evaluate {
            expression,
            frame,
            context,
        } => {
            let mut p = json!({ "expression": expression });
            if let Some(f) = frame {
                p["frameId"] = json!(f);
            }
            if let Some(c) = context {
                if !matches!(c.as_str(), "watch" | "repl" | "hover") {
                    return Err(output::invalid_arg(format!("invalid context '{c}'")));
                }
                p["context"] = json!(c);
            }
            if !config.security.allow_evaluate {
                return Err(BridgeError::new(
                    ErrorCode::ConfigInvalid,
                    "evaluation disabled by security policy",
                ));
            }
            ("inspect.evaluate", p)
        }
    };
    if let (Some(obj), Some(b)) = (params.as_object_mut(), base.as_object()) {
        for (k, v) in b {
            obj.entry(k.clone()).or_insert(v.clone());
        }
    }
    let data = client.call(method, params).await?;
    let sid = Envelope::session_id_from(&data).or_else(|| cli.global.session.clone());
    Ok((data, sid))
}

async fn events_command(
    cli: &Cli,
    _config: &Config,
    follow: bool,
    after: Option<u64>,
    event: Option<String>,
    limit: usize,
) -> Result<(Value, Option<String>)> {
    let client = daemon_client(cli).await?;
    let mut cursor = after.unwrap_or(0);
    let mut collected: Vec<Value> = Vec::new();

    if !follow {
        let params = json!({
            "sessionId": cli.global.session,
            "after": cursor,
            "limit": limit,
        });
        let data = client.call("events.list", params).await?;
        return Ok((data, cli.global.session.clone()));
    }

    // Follow mode: stream events as JSONL-ish array growth; emit each event.
    // For text mode we print incrementally below via returned Vec.
    loop {
        let params = json!({
            "sessionId": cli.global.session,
            "kind": event,
            "after": cursor,
            "timeoutMs": 30_000,
        });
        match client.call("events.wait", params).await {
            Ok(ev) => {
                if let Some(id) = ev.get("event_id").and_then(|v| v.as_u64()) {
                    cursor = id;
                }
                collected.push(ev);
                // In JSON mode the envelope prints once at the end; for
                // follow we print incrementally to stdout as JSONL.
                if cli.global.format == "json" {
                    println!(
                        "{}",
                        serde_json::to_string(&collected.last().unwrap()).unwrap_or_default()
                    );
                }
            }
            Err(e) if e.code == ErrorCode::DapRequestTimeout => continue,
            Err(e) => return Err(e),
        }
    }
}
