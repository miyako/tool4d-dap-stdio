use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::core::errors::{BridgeError, ErrorCode, Result};

/// Bridge configuration (DESIGN.md §13). Precedence: CLI args > env >
/// project config > user config > defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub connection: ConnectionConfig,
    pub process: ProcessConfig,
    pub output: OutputConfig,
    pub security: SecurityConfig,
    pub permissions: PermissionsConfig,
    pub audit: AuditConfig,
    pub service: ServiceConfig,
    #[serde(default)]
    pub source_mappings: Vec<SourceMapping>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionConfig {
    pub host: String,
    /// Explicit debugger port.
    pub port: Option<u16>,
    /// 4D application server port; debugger port derivation is provisional
    /// pending Phase 0 transport verification.
    pub server_port: Option<u16>,
    pub timeout_ms: u64,
    /// Wire envelope: `raw` | `dap-field` | `auto`.
    pub envelope: String,
    /// Transport: `tcp` (Content-Length DAP, the confirmed 4D framing) |
    /// `tcp-lines` | `websocket` | `stdio`.
    pub transport: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessConfig {
    pub startup_timeout_ms: u64,
    pub preserve_process_on_disconnect: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    pub format: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityConfig {
    pub allow_evaluate: bool,
    pub allow_process_launch: bool,
    pub allow_remote_hosts: bool,
}

/// Permission profile ceiling for the daemon (§15.3): `read-only` |
/// `inspect` | `debug` | `full-control`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionsConfig {
    pub profile: String,
}

impl Default for PermissionsConfig {
    fn default() -> Self {
        Self {
            profile: "full-control".into(),
        }
    }
}

/// Audit trail settings (§15.6).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditConfig {
    pub enabled: bool,
    /// Override path; default is `<state dir>/audit.jsonl`.
    pub path: Option<String>,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: None,
        }
    }
}

/// Optional HTTP/SSE service binding (§14). `None` disables the service.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct ServiceConfig {
    /// e.g. `"127.0.0.1:19816"`. Loopback only unless
    /// `security.allow_remote_hosts` is set.
    pub http_bind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceMapping {
    pub remote: String,
    pub local: String,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: None,
            server_port: None,
            timeout_ms: 15_000,
            envelope: "auto".into(),
            transport: "tcp".into(),
        }
    }
}

impl Default for ProcessConfig {
    fn default() -> Self {
        Self {
            startup_timeout_ms: 60_000,
            preserve_process_on_disconnect: true,
        }
    }
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            format: "text".into(),
            color: "auto".into(),
        }
    }
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            allow_evaluate: true,
            allow_process_launch: true,
            allow_remote_hosts: false,
        }
    }
}

/// Project-local config path (§13.2).
pub fn project_config_path() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let candidate = cwd.join(".4d").join("debugger.toml");
    candidate.exists().then_some(candidate)
}

/// User config path.
pub fn user_config_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        return std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join("Library/Application Support/4d-debugger/config.toml"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .map(|d| d.join("4d-debugger/config.toml"));
    }
    #[cfg(windows)]
    {
        return std::env::var("APPDATA")
            .ok()
            .map(|a| PathBuf::from(a).join("4d-debugger/config.toml"));
    }
    #[allow(unreachable_code)]
    None
}

/// Load config: explicit `--config` path > env vars > project > user >
/// defaults. Returns the merged config.
pub fn load(explicit: Option<&std::path::Path>) -> Result<Config> {
    let mut config = Config::default();

    // Lowest precedence first: user, then project, then env overlay.
    for path in [user_config_path(), project_config_path()]
        .into_iter()
        .flatten()
    {
        if path.exists() {
            merge_file(&mut config, &path)?;
        }
    }
    if let Some(path) = explicit {
        merge_file(&mut config, path)?;
    }
    apply_env(&mut config);
    validate(&config)?;
    Ok(config)
}

fn merge_file(config: &mut Config, path: &std::path::Path) -> Result<()> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        BridgeError::new(
            ErrorCode::ConfigInvalid,
            format!("cannot read config {}: {e}", path.display()),
        )
    })?;
    let partial: ConfigFile = toml::from_str(&text).map_err(|e| {
        BridgeError::new(
            ErrorCode::ConfigInvalid,
            format!("invalid config {}: {e}", path.display()),
        )
    })?;
    partial.apply(config);
    Ok(())
}

/// TOML deserialization target; every section optional so partial files
/// merge cleanly.
#[derive(Debug, Default, Deserialize)]
struct ConfigFile {
    connection: Option<ConnectionSection>,
    process: Option<ProcessSection>,
    output: Option<OutputSection>,
    security: Option<SecuritySection>,
    permissions: Option<PermissionsSection>,
    audit: Option<AuditSection>,
    service: Option<ServiceSection>,
    source_mappings: Option<Vec<SourceMapping>>,
}

#[derive(Debug, Default, Deserialize)]
struct ConnectionSection {
    host: Option<String>,
    port: Option<u16>,
    server_port: Option<u16>,
    timeout_ms: Option<u64>,
    envelope: Option<String>,
    transport: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ProcessSection {
    startup_timeout_ms: Option<u64>,
    preserve_process_on_disconnect: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct OutputSection {
    format: Option<String>,
    color: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct SecuritySection {
    allow_evaluate: Option<bool>,
    allow_process_launch: Option<bool>,
    allow_remote_hosts: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct PermissionsSection {
    profile: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct AuditSection {
    enabled: Option<bool>,
    path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ServiceSection {
    http_bind: Option<String>,
}

impl ConfigFile {
    fn apply(self, config: &mut Config) {
        if let Some(c) = self.connection {
            if let Some(v) = c.host {
                config.connection.host = v;
            }
            if let Some(v) = c.port {
                config.connection.port = Some(v);
            }
            if let Some(v) = c.server_port {
                config.connection.server_port = Some(v);
            }
            if let Some(v) = c.timeout_ms {
                config.connection.timeout_ms = v;
            }
            if let Some(v) = c.envelope {
                config.connection.envelope = v;
            }
            if let Some(v) = c.transport {
                config.connection.transport = v;
            }
        }
        if let Some(p) = self.process {
            if let Some(v) = p.startup_timeout_ms {
                config.process.startup_timeout_ms = v;
            }
            if let Some(v) = p.preserve_process_on_disconnect {
                config.process.preserve_process_on_disconnect = v;
            }
        }
        if let Some(o) = self.output {
            if let Some(v) = o.format {
                config.output.format = v;
            }
            if let Some(v) = o.color {
                config.output.color = v;
            }
        }
        if let Some(s) = self.security {
            if let Some(v) = s.allow_evaluate {
                config.security.allow_evaluate = v;
            }
            if let Some(v) = s.allow_process_launch {
                config.security.allow_process_launch = v;
            }
            if let Some(v) = s.allow_remote_hosts {
                config.security.allow_remote_hosts = v;
            }
        }
        if let Some(p) = self.permissions
            && let Some(v) = p.profile
        {
            config.permissions.profile = v;
        }
        if let Some(a) = self.audit {
            if let Some(v) = a.enabled {
                config.audit.enabled = v;
            }
            if let Some(v) = a.path {
                config.audit.path = Some(v);
            }
        }
        if let Some(s) = self.service
            && let Some(v) = s.http_bind
        {
            config.service.http_bind = Some(v);
        }
        if let Some(m) = self.source_mappings {
            config.source_mappings = m;
        }
    }
}

fn apply_env(config: &mut Config) {
    let env = std::env::var;
    if let Ok(v) = env("FOURD_DEBUGGER_HOST") {
        config.connection.host = v;
    }
    if let Ok(v) = env("FOURD_DEBUGGER_PORT")
        && let Ok(p) = v.parse()
    {
        config.connection.port = Some(p);
    }
    if let Ok(v) = env("FOURD_DEBUGGER_SERVER_PORT")
        && let Ok(p) = v.parse()
    {
        config.connection.server_port = Some(p);
    }
    if let Ok(v) = env("FOURD_DEBUGGER_TIMEOUT")
        && let Ok(ms) = v.parse()
    {
        config.connection.timeout_ms = ms;
    }
    if let Ok(v) = env("FOURD_DEBUGGER_PERMISSION_PROFILE") {
        config.permissions.profile = v;
    }
    if let Ok(v) = env("FOURD_DEBUGGER_AUDIT") {
        config.audit.enabled = matches!(v.as_str(), "1" | "true" | "yes" | "on");
    }
    if let Ok(v) = env("FOURD_DEBUGGER_LOG_LEVEL") {
        // Logging is initialized before config load in main; store nothing.
        let _ = v;
    }
    if let Ok(v) = env("FOURD_DEBUGGER_CONFIG") {
        // Explicit env-specified config file: reload layered on top.
        if let Ok(text) = std::fs::read_to_string(&v)
            && let Ok(file) = toml::from_str::<ConfigFile>(&text)
        {
            file.apply(config);
        }
    }
}

fn validate(config: &Config) -> Result<()> {
    let c = &config.connection;
    if let Some(p) = c.port
        && p == 0
    {
        return Err(invalid("port must be 1-65535"));
    }
    if let Some(p) = c.server_port
        && p == 0
    {
        return Err(invalid("server_port must be 1-65535"));
    }
    let host = c.host.as_str();
    let is_local = matches!(host, "127.0.0.1" | "localhost" | "::1");
    if !is_local && !config.security.allow_remote_hosts {
        return Err(BridgeError::new(
            ErrorCode::ConfigInvalid,
            format!("remote host '{host}' requires security.allow_remote_hosts = true"),
        ));
    }
    if !matches!(
        c.transport.as_str(),
        "websocket" | "tcp" | "tcp-lines" | "stdio"
    ) {
        return Err(invalid(&format!("unknown transport '{}'", c.transport)));
    }
    crate::security::PermissionProfile::parse(&config.permissions.profile)?;
    Ok(())
}

fn invalid(msg: &str) -> BridgeError {
    BridgeError::new(ErrorCode::ConfigInvalid, msg)
}
