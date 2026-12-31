use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use tool4d_dap_stdio::core::session::{DebugSession, TargetInfo};
use tool4d_dap_stdio::core::state::{Lifecycle, ProcessOwnership, TargetKind};
use tool4d_dap_stdio::dap::message::Message;
use tool4d_dap_stdio::transport::{EnvelopeMode, FramedTransport};

struct FakeAdapter {
    requests: mpsc::UnboundedReceiver<(u64, String, serde_json::Value)>,
    writer: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    next_seq: u64,
}

impl FakeAdapter {
    fn pair() -> (
        FramedTransport<
            tokio::io::ReadHalf<tokio::io::DuplexStream>,
            tokio::io::WriteHalf<tokio::io::DuplexStream>,
        >,
        Self,
    ) {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let transport = FramedTransport::new(ar, aw, EnvelopeMode::Raw);
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut reader = BufReader::new(br);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        if let Ok(msg) = serde_json::from_str::<Message>(t)
                            && msg.kind == tool4d_dap_stdio::dap::message::MessageKind::Request
                        {
                            let _ = tx.send((
                                msg.seq,
                                msg.command.unwrap_or_default(),
                                msg.arguments.or(msg.body).unwrap_or(json!({})),
                            ));
                        }
                    }
                }
            }
        });
        (
            transport,
            Self {
                requests: rx,
                writer: bw,
                next_seq: 1,
            },
        )
    }

    async fn next_request(&mut self) -> (u64, String, serde_json::Value) {
        tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .expect("request timeout")
            .expect("adapter closed")
    }

    async fn respond(&mut self, request_seq: u64, body: serde_json::Value) {
        let msg = json!({ "seq": self.next_seq, "type": "response", "request_seq": request_seq, "success": true, "body": body });
        self.next_seq += 1;
        let text = serde_json::to_string(&msg).unwrap();
        let _ = self.writer.write_all(text.as_bytes()).await;
        let _ = self.writer.write_all(b"\n").await;
        let _ = self.writer.flush().await;
    }

    async fn refuse(&mut self, request_seq: u64) {
        let msg = json!({ "seq": self.next_seq, "type": "response", "request_seq": request_seq, "success": false, "message": "refused" });
        self.next_seq += 1;
        let _ = self.writer.write_all(format!("{msg}\n").as_bytes()).await;
        let _ = self.writer.flush().await;
    }

    async fn emit(&mut self, event: &str, body: serde_json::Value) {
        let msg = json!({ "seq": self.next_seq, "type": "event", "event": event, "body": body });
        self.next_seq += 1;
        let text = serde_json::to_string(&msg).unwrap();
        let _ = self.writer.write_all(text.as_bytes()).await;
        let _ = self.writer.write_all(b"\n").await;
        let _ = self.writer.flush().await;
    }
}

fn target() -> TargetInfo {
    TargetInfo {
        kind: TargetKind::Tool4d,
        process_ownership: ProcessOwnership::AttachedExternal,
        executable: None,
        endpoint: Some("fake".into()),
        pid: None,
    }
}

#[tokio::test]
async fn session_attach_handshake_and_stop() {
    let (transport, mut adapter) = FakeAdapter::pair();
    let attach_fut = tokio::spawn(DebugSession::attach(
        "dbg_test".into(),
        transport,
        json!({}),
        target(),
        Duration::from_secs(5),
    ));

    // initialize
    let (seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "initialize");
    adapter
        .respond(seq, json!({ "supportsConfigurationDoneRequest": true }))
        .await;

    // attach
    let (seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "attach");
    adapter.respond(seq, json!({})).await;
    // The client waits for `initialized`, then answers configurationDone.
    adapter.emit("initialized", json!({})).await;
    let (seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "configurationDone");
    adapter.respond(seq, json!({})).await;

    let session = attach_fut.await.unwrap().unwrap();
    assert_eq!(session.lifecycle().await, Lifecycle::Ready);

    // capabilities recorded
    let caps = session.capabilities().await;
    assert!(caps.supports("supportsConfigurationDoneRequest"));

    // stopped event -> lifecycle Stopped, generation 1
    adapter
        .emit("stopped", json!({ "reason": "breakpoint", "threadId": 7 }))
        .await;
    let stop = session
        .wait_for_stop(0, Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(stop.kind, "stopped");
    // wait for forwarder to update state
    tokio::time::sleep(Duration::from_millis(50)).await;
    let status = session.status().await;
    assert_eq!(status.state, Lifecycle::Stopped);
    assert_eq!(status.execution.stop_generation, 1);
    assert_eq!(status.execution.thread_id, Some(7));

    // stack trace requires stopped state
    let s2 = session.clone();
    let fut = tokio::spawn(async move { s2.stack_trace(7).await });
    let (req_seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "stackTrace");
    adapter
        .respond(
            req_seq,
            json!({ "stackFrames": [{ "id": 1, "name": "main" }] }),
        )
        .await;
    let stack = fut.await.unwrap().unwrap();
    assert_eq!(stack["stackFrames"][0]["name"], json!("main"));

    // continue -> running
    let s3 = session.clone();
    let cont = tokio::spawn(async move { s3.continue_exec(7).await });
    let (seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "continue");
    adapter.respond(seq, json!({ "continue": true })).await;
    cont.await.unwrap().unwrap();

    session.disconnect().await.unwrap();
    assert_eq!(session.lifecycle().await, Lifecycle::Disconnected);
}

#[tokio::test]
async fn inspect_requires_stopped_state() {
    let (transport, mut adapter) = FakeAdapter::pair();
    let attach_fut = tokio::spawn(DebugSession::attach(
        "dbg_test2".into(),
        transport,
        json!({}),
        target(),
        Duration::from_secs(5),
    ));
    let (seq, _, _) = adapter.next_request().await;
    adapter.respond(seq, json!({ "capabilities": {} })).await;
    let (seq, _, _) = adapter.next_request().await;
    adapter.respond(seq, json!({})).await;
    adapter.emit("initialized", json!({})).await;
    let (seq, cmd, _) = adapter.next_request().await;
    assert_eq!(cmd, "configurationDone");
    adapter.respond(seq, json!({})).await;
    let session = attach_fut.await.unwrap().unwrap();

    // Not stopped: stackTrace must fail with SESSION_NOT_STOPPED.
    let err = session.stack_trace(1).await.unwrap_err();
    assert_eq!(
        err.code,
        tool4d_dap_stdio::core::ErrorCode::SessionNotStopped
    );

    session.shutdown().await;
}

async fn attached(id: &str) -> (std::sync::Arc<DebugSession>, FakeAdapter) {
    let (transport, mut adapter) = FakeAdapter::pair();
    let attach = tokio::spawn(DebugSession::attach(
        id.into(),
        transport,
        json!({}),
        target(),
        Duration::from_secs(5),
    ));
    for _ in 0..2 {
        let (seq, _, _) = adapter.next_request().await;
        adapter.respond(seq, json!({})).await;
    }
    adapter.emit("initialized", json!({})).await;
    let (seq, _, _) = adapter.next_request().await;
    adapter.respond(seq, json!({})).await;
    (attach.await.unwrap().unwrap(), adapter)
}

/// Issue #8: 4D sends the next `stopped` event before the reply to the
/// request that caused it.
#[tokio::test]
async fn stop_sent_before_the_reply_is_kept() {
    let (session, mut adapter) = attached("dbg_order").await;
    let stopped = json!({ "reason": "step", "threadId": 7 });
    adapter.emit("stopped", stopped.clone()).await;
    session
        .wait_for_stop(0, Duration::from_secs(2))
        .await
        .unwrap();

    for command in ["next", "stepIn", "stepOut", "continue"] {
        let before = session.status().await;
        let s = session.clone();
        let request = tokio::spawn(async move {
            match command {
                "next" => s.next(7).await,
                "stepIn" => s.step_in(7).await,
                "stepOut" => s.step_out(7).await,
                _ => s.continue_exec(7).await,
            }
        });
        let (seq, sent, args) = adapter.next_request().await;
        assert_eq!(sent, command);
        assert_eq!(args["threadId"], json!(7));
        // In flight: running, so inspection is refused.
        assert_eq!(session.lifecycle().await, Lifecycle::Running);

        adapter.emit("stopped", stopped.clone()).await;
        session
            .wait_for_stop(before.last_event_id, Duration::from_secs(2))
            .await
            .unwrap();
        // A waiter that has the event also sees the state it caused.
        assert_eq!(session.lifecycle().await, Lifecycle::Stopped);
        adapter.respond(seq, json!({})).await;
        request.await.unwrap().unwrap();

        let after = session.status().await;
        assert_eq!(after.state, Lifecycle::Stopped, "{command}");
        assert!(after.execution.stopped && !after.execution.running);
        assert_eq!(
            after.execution.stop_generation,
            before.execution.stop_generation + 1
        );
    }
    session.shutdown().await;
}

#[tokio::test]
async fn refused_step_leaves_the_session_stopped() {
    let (session, mut adapter) = attached("dbg_refused").await;
    adapter
        .emit("stopped", json!({ "reason": "step", "threadId": 7 }))
        .await;
    session
        .wait_for_stop(0, Duration::from_secs(2))
        .await
        .unwrap();
    let s = session.clone();
    let request = tokio::spawn(async move { s.next(7).await });
    let (seq, _, _) = adapter.next_request().await;
    adapter.refuse(seq).await;
    request.await.unwrap().unwrap_err();
    let status = session.status().await;
    assert_eq!(status.state, Lifecycle::Stopped);
    assert!(status.execution.stopped);
    session.shutdown().await;
}

/// Issue #11: a wait that starts after the stop returns that stop; once
/// resumed, the old stop is not returned again (issue #3).
#[tokio::test]
async fn default_wait_finds_the_current_stop_only() {
    let (session, mut adapter) = attached("dbg_wait").await;
    adapter
        .emit("stopped", json!({ "reason": "breakpoint", "threadId": 7 }))
        .await;
    let stop = session
        .wait_for_stop(0, Duration::from_secs(2))
        .await
        .unwrap();
    adapter.emit("output", json!({ "output": "x" })).await;
    session
        .wait_for_event(Some("output"), 0, Duration::from_secs(2))
        .await
        .unwrap();

    let cursor = session.default_wait_cursor(Some("stopped")).await;
    let found = session
        .wait_for_stop(cursor, Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(found.event_id, stop.event_id);
    // Other kinds still start from now.
    let latest = session.last_event_id().await;
    assert_eq!(session.default_wait_cursor(Some("output")).await, latest);
    assert_eq!(session.default_wait_cursor(None).await, latest);

    let s = session.clone();
    let request = tokio::spawn(async move { s.continue_exec(7).await });
    let (seq, _, _) = adapter.next_request().await;
    adapter.respond(seq, json!({})).await;
    request.await.unwrap().unwrap();
    assert_eq!(session.default_wait_cursor(Some("stopped")).await, latest);
    session.shutdown().await;
}
