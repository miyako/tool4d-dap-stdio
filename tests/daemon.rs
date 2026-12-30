use serde_json::json;

use tool4d_dap_stdio::daemon::ipc::{self, DaemonClient, IPC_PROTOCOL_VERSION, IpcRequest};

/// Spin up real daemons in temp state dirs and exercise IPC. Runs as a
/// single test because FOURD_DEBUGGER_STATE_DIR is process-global.
#[tokio::test]
async fn daemon_lifecycle_and_dispatch() {
    // --- daemon 1: ping, dispatch errors, shutdown ---
    let dir1 = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("FOURD_DEBUGGER_STATE_DIR", dir1.path()) };
    let config = tool4d_dap_stdio::config::Config::default();
    let serve1 = tokio::spawn(tool4d_dap_stdio::daemon::server::serve(config));

    let mut client = None;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if let Ok(Some(c)) = DaemonClient::connect_existing().await {
            client = Some(c);
            break;
        }
    }
    let client = client.expect("daemon did not start");

    let pong = client.call("ping", json!({})).await.unwrap();
    assert!(pong.get("instanceId").is_some());

    let err = client.call("no.such.method", json!({})).await.unwrap_err();
    assert_eq!(err.code, tool4d_dap_stdio::core::ErrorCode::InvalidArgument);

    let err = client.call("session.status", json!({})).await.unwrap_err();
    assert_eq!(err.code, tool4d_dap_stdio::core::ErrorCode::SessionNotFound);

    // Bad token rejected.
    let req = IpcRequest {
        protocol_version: IPC_PROTOCOL_VERSION,
        request_id: "req_bad".into(),
        token: None,
        caller: None,
        profile: None,
        method: "ping".into(),
        params: json!({}),
    };
    let resp = ipc::call(&client.endpoint, "wrong-token", req)
        .await
        .unwrap();
    assert!(!resp.ok);
    assert_eq!(resp.error.unwrap().message, "invalid daemon token");

    client.call("daemon.shutdown", json!({})).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let _ = serve1.await;

    // Identity file should be gone; connect_existing reports no daemon.
    assert!(DaemonClient::connect_existing().await.unwrap().is_none());

    // --- daemon 2: auto-start via connect_or_start in a fresh dir ---
    let dir2 = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("FOURD_DEBUGGER_STATE_DIR", dir2.path());
        // current_exe() in tests is the test harness; point auto-start at
        // the real 4d-debugger binary built by cargo.
        std::env::set_var(
            "FOURD_DEBUGGER_DAEMON_EXE",
            env!("CARGO_BIN_EXE_4d-debugger"),
        );
    }
    let client2 = DaemonClient::connect_or_start()
        .await
        .expect("auto-start failed");
    let pong2 = client2.call("ping", json!({})).await.unwrap();
    assert!(pong2.get("instanceId").is_some());
    client2.call("daemon.shutdown", json!({})).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
}
