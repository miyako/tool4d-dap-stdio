//! End-to-end: the real `4d-debugger` binary and its daemon against a fake
//! DAP server that behaves like 4D Server 21.2 where it matters here: it
//! sends `stopped` before the reply that caused it, and answers `evaluate`
//! at once with an empty result.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

type Requests = Arc<Mutex<Vec<(String, Value)>>>;

fn fake_4d() -> (u16, Requests) {
    fake_4d_refusing(0)
}

/// Like `fake_4d`, but the first `refused` handshakes fail, as they can
/// while 4D Server is still starting.
fn fake_4d_refusing(refused: usize) -> (u16, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Requests::default();
    let log = requests.clone();
    std::thread::spawn(move || {
        for (i, stream) in listener.incoming().flatten().enumerate() {
            let log = log.clone();
            std::thread::spawn(move || serve(stream, &log, i >= refused));
        }
    });
    (port, requests)
}

fn serve(mut stream: TcpStream, log: &Requests, accept: bool) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            if let Some(n) = line.strip_prefix("Content-Length:") {
                length = n.trim().parse().unwrap();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        let command = request["command"].as_str().unwrap().to_string();
        let arguments = request["arguments"].clone();
        let mut send = |message: Value| {
            let text = message.to_string();
            let _ = write!(stream, "Content-Length: {}\r\n\r\n{text}", text.len());
        };
        if matches!(command.as_str(), "next" | "continue" | "evaluate") {
            send(json!({ "seq": 1, "type": "event", "event": "stopped",
                "body": { "reason": "breakpoint", "threadId": 7 } }));
        }
        let body = match command.as_str() {
            "evaluate" => json!({ "result": "", "variablesReference": 0 }),
            "setBreakpoints" => json!({ "breakpoints": arguments["breakpoints"]
                .as_array().unwrap().iter()
                .map(|_| json!({ "verified": true })).collect::<Vec<_>>() }),
            "stackTrace" => json!({ "stackFrames": [{ "id": 1, "name": "total", "line": 5 }] }),
            _ => json!({}),
        };
        send(
            json!({ "seq": 1, "type": "response", "request_seq": request["seq"],
            "command": command, "success": accept, "body": body }),
        );
        if command == "attach" {
            send(json!({ "seq": 1, "type": "event", "event": "initialized" }));
        }
        log.lock().unwrap().push((command, arguments));
    }
}

/// Runs the binary with its own daemon, which is stopped on drop.
struct Cli {
    state: tempfile::TempDir,
}

impl Cli {
    fn new() -> Self {
        Self {
            state: tempfile::tempdir().unwrap(),
        }
    }

    fn run(&self, args: &[&str]) -> (i32, Value) {
        let output = Command::new(env!("CARGO_BIN_EXE_4d-debugger"))
            .args(["-f", "json"])
            .args(args)
            .env("FOURD_DEBUGGER_STATE_DIR", self.state.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        let value = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {text} {output:?}"));
        (output.status.code().unwrap(), value)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, value) = self.run(args);
        assert_eq!((code, &value["ok"]), (0, &json!(true)), "{args:?}: {value}");
        value["data"].clone()
    }

    fn attach(&self, port: u16) {
        self.ok(&["--port", &port.to_string(), "attach"]);
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_4d-debugger"))
            .args(["daemon", "stop"])
            .env("FOURD_DEBUGGER_STATE_DIR", self.state.path())
            .output();
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn trigger_wait_step_and_continue() {
    let (port, requests) = fake_4d();
    let cli = Cli::new();
    cli.attach(port);

    // Nothing is stopped: refuse instead of sending no thread (#10).
    let (code, value) = cli.run(&["execution", "continue"]);
    assert_eq!(code, 7);
    assert_eq!(value["error"]["code"], json!("SESSION_NOT_STOPPED"));

    // The stop happens before the separate wait starts (#11).
    let data = cli.ok(&["inspect", "evaluate", "--expression", "total()"]);
    assert_eq!(data["warnings"].as_array().unwrap().len(), 1); // #14
    let stop = cli.ok(&["wait", "--event", "stopped", "--timeout", "2s"]);

    // Still stopped after a step, so the stack can be read (#8).
    cli.ok(&["execution", "step-over"]);
    assert_eq!(cli.ok(&["status"])["execution"]["stopped"], json!(true));
    cli.ok(&["inspect", "stack"]);

    cli.ok(&["execution", "continue"]);
    let next = cli.ok(&["wait", "--event", "stopped", "--timeout", "2s"]);
    assert!(next["event_id"].as_u64() > stop["event_id"].as_u64());

    let log = requests.lock().unwrap();
    let resumed: Vec<_> = log.iter().filter(|(c, _)| c == "continue").collect();
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0].1["threadId"], json!(7));
}

#[test]
fn breakpoint_lines_and_class_warning() {
    let (port, requests) = fake_4d();
    let cli = Cli::new();
    cli.attach(port);
    let classes = cli.state.path().join("Project/Sources/Classes");
    std::fs::create_dir_all(&classes).unwrap();
    let class = classes.join("Invoice.4dm");
    std::fs::write(&class, "Class constructor()\n\t\nFunction a()\n").unwrap();
    let method = cli.state.path().join("total.4dm");
    std::fs::write(&method, "#DECLARE() -> $r : Real\n$r:=1\n").unwrap();

    let set = |file: &Path, line: &str| {
        cli.ok(&["breakpoints", "set", "--file", text(file), "--line", line])
    };
    assert!(set(&method, "2").get("warnings").is_none());
    assert!(set(&method, "3").get("warnings").is_none());
    assert!(set(&class, "2").get("warnings").is_none());
    let replaced = set(&class, "3");
    assert!(replaced["warnings"][0].as_str().unwrap().contains("[2]"));
    let cleared = cli.ok(&["breakpoints", "clear"]);
    assert_eq!(cleared["warnings"].as_array().unwrap().len(), 1);

    // #DECLARE methods need two lines added, not one (#9).
    let log = requests.lock().unwrap();
    let (_, first) = log.iter().find(|(c, _)| c == "setBreakpoints").unwrap();
    assert_eq!(first["breakpoints"][0]["line"], json!(4));
}

#[test]
fn failed_scenario_fails_the_command() {
    let (port, _) = fake_4d();
    let cli = Cli::new();
    let file = cli.state.path().join("scenario.json");
    let run = |steps: Value| {
        let scenario = json!({ "version": 1, "target": { "attach": { "port": port } },
            "steps": steps });
        std::fs::write(&file, scenario.to_string()).unwrap();
        cli.run(&["scenario", "run", text(&file)])
    };

    // evaluate, then wait: the stop comes first (#11).
    let (code, value) = run(json!([
        { "evaluate": "total()" },
        { "wait": "stopped", "timeoutMs": 2000 },
        { "continue": true }
    ]));
    assert_eq!((code, &value["ok"]), (0, &json!(true)), "{value}");
    assert_eq!(value["data"]["steps"].as_array().unwrap().len(), 4);

    let (code, value) = run(json!([
        { "evaluate": "$a", "assert": { "equals": "1" } },
        { "snapshot": true }
    ]));
    assert_eq!((code, &value["ok"]), (7, &json!(false)), "{value}");
    assert_eq!(value["error"]["code"], json!("EVALUATION_FAILED"));
    let steps = value["data"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "stops at the failed step");
    assert_eq!(steps[1]["error_code"], json!("EVALUATION_FAILED"));
    assert!(value["sessionId"].is_string());
}

#[cfg(unix)]
fn fake_server(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn launch_retries_a_refused_handshake_and_reports_the_pid() {
    let (port, requests) = fake_4d_refusing(2);
    let cli = Cli::new();
    let server = fake_server(cli.state.path(), "server", "exec sleep 60");
    let status = cli.ok(&[
        "--port",
        &port.to_string(),
        "launch",
        "--executable",
        text(&server),
        "--project",
        "App.4DProject",
    ]);
    let pid = status["target"]["pid"].as_i64().unwrap() as libc::pid_t;
    // SAFETY: the test started this process; signal 0 only checks it.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    let log = requests.lock().unwrap();
    assert_eq!(log.iter().filter(|(c, _)| c == "initialize").count(), 3);
    unsafe { libc::kill(pid, libc::SIGTERM) };
}

/// Issue #12: the caller gets no session from a failed launch, so the
/// process must not stay behind.
#[cfg(unix)]
#[test]
fn failed_launch_stops_its_process() {
    let cli = Cli::new();
    let dir = cli.state.path();
    // Bind and release a port so that nothing listens on it.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    let launch = |exe: &Path| {
        cli.run(&[
            "--port",
            &port,
            "--timeout",
            "1500",
            "launch",
            "--executable",
            text(exe),
            "--project",
            "App.4DProject",
        ])
    };

    let (code, value) = launch(&fake_server(dir, "hangs", "exec sleep 60"));
    assert_eq!(code, 4, "{value}");
    let details = &value["error"]["details"];
    assert_eq!(details["processStopped"], json!(true));
    let pid = details["pid"].as_i64().unwrap() as libc::pid_t;
    // SAFETY: signal 0 only checks that the process exists.
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "process {pid} still runs"
    );

    let (code, value) = launch(&fake_server(dir, "exits", "echo no licence >&2; exit 3"));
    assert_eq!(code, 12, "{value}");
    assert_eq!(value["error"]["details"]["exitCode"], json!(3));
}
