use std::path::PathBuf;

use serde::Serialize;

/// A candidate 4D installation found on this machine.
#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredExecutable {
    pub path: PathBuf,
    /// How it was found: `path`, `tool`, `macos-app`, `common-dir`, etc.
    pub source: String,
    /// Best-effort product guess.
    pub product_hint: String,
}

/// Conventional install locations per platform. Nothing here is treated as
/// authoritative; `doctor` reports candidates and requires explicit
/// selection unless configuration pins one (§9A).
pub fn candidate_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for app in ["4D", "4D Server"] {
            out.push(PathBuf::from(format!("/Applications/{app}.app/Contents/MacOS/{app}")));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(program_files) = std::env::var("ProgramFiles") {
            out.push(PathBuf::from(format!(r"{program_files}\4D\4D.exe")));
        }
    }
    #[cfg(target_os = "linux")]
    {
        for p in ["/opt/4D/4D", "/usr/local/bin/4D", "/usr/bin/4D"] {
            out.push(PathBuf::from(p));
        }
    }
    out
}

/// Executables named `4D`, `4D Server`, or `tool4d` found on `PATH`.
pub async fn which_candidates() -> Vec<DiscoveredExecutable> {
    let names: &[&str] = if cfg!(windows) {
        &["4D.exe", "tool4d.exe"]
    } else {
        &["4D", "tool4d"]
    };
    let mut found = Vec::new();
    for name in names {
        if let Ok(output) = tokio::process::Command::new("which")
            .arg(name)
            .output()
            .await
        {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    found.push(DiscoveredExecutable {
                        path: PathBuf::from(path),
                        source: "path".to_string(),
                        product_hint: (*name).to_string(),
                    });
                }
            }
        }
    }
    found
}
