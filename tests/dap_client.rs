use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc};

use tool4d_dap_stdio::dap::client;
use tool4d_dap_stdio::dap::message::{Message, commands};
use tool4d_dap_stdio::transport::{EnvelopeMode, FramedTransport};

/// Server end of a fake DAP adapter. Reads requests, lets the test write
/// responses/events manually.
pub struct FakeAdapter {
    pub requests: mpsc::UnboundedReceiver<(u64, String, Value)>,
    writer: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    next_seq: Arc<Mutex<u64>>,
}

impl FakeAdapter {
    /// Connect a client transport and adapter over an in-memory duplex pair.
    pub fn pair() -> (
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
        let next_seq = Arc::new(Mutex::new(1));
        let seq = next_seq.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(br);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(msg) = serde_json::from_str::<Message>(trimmed)
                            && msg.kind == tool4d_dap_stdio::dap::message::MessageKind::Request
                        {
                            let _ = tx.send((
                                msg.seq,
                                msg.command.unwrap_or_default(),
                                msg.arguments.or(msg.body).unwrap_or(Value::Null),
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
                next_seq: seq,
            },
        )
    }

    /// Write a DAP response for `request_seq`.
    pub async fn respond(&mut self, request_seq: u64, success: bool, body: Value) {
        let seq = {
            let mut s = self.next_seq.lock().await;
            let v = *s;
            *s += 1;
            v
        };
        let msg = json!({
            "seq": seq,
            "type": "response",
            "request_seq": request_seq,
            "success": success,
            "body": body,
        });
        self.write_raw(&msg).await;
    }

    /// Write a DAP event.
    pub async fn emit(&mut self, event: &str, body: Value) {
        let seq = {
            let mut s = self.next_seq.lock().await;
            let v = *s;
            *s += 1;
            v
        };
        let msg = json!({
            "seq": seq,
            "type": "event",
            "event": event,
            "body": body,
        });
        self.write_raw(&msg).await;
    }

    async fn write_raw(&mut self, value: &Value) {
        let text = serde_json::to_string(value).unwrap();
        let _ = self.writer.write_all(text.as_bytes()).await;
        let _ = self.writer.write_all(b"\n").await;
        let _ = self.writer.flush().await;
    }
}

#[tokio::test]
async fn client_correlates_responses_and_receives_events() {
    let (transport, mut adapter) = FakeAdapter::pair();
    let mut parts = client::spawn(transport, 16);

    // initialize (spawn so the request is actually sent while we await the
    // adapter side)
    let client = parts.client.clone();
    let init = tokio::spawn(async move { client.initialize(Duration::from_secs(5)).await });
    let (seq, command, _body) = adapter.requests.recv().await.unwrap();
    assert_eq!(command, commands::INITIALIZE);
    adapter
        .respond(
            seq,
            true,
            json!({ "capabilities": { "supportsConfigurationDoneRequest": true } }),
        )
        .await;
    let caps = init.await.unwrap().unwrap();
    assert_eq!(
        caps["capabilities"]["supportsConfigurationDoneRequest"],
        json!(true)
    );

    // attach
    let client = parts.client.clone();
    let attach =
        tokio::spawn(async move { client.attach(json!({}), Duration::from_secs(5)).await });
    let (seq, command, _) = adapter.requests.recv().await.unwrap();
    assert_eq!(command, commands::ATTACH);
    adapter.respond(seq, true, json!({})).await;
    attach.await.unwrap().unwrap();

    // Event delivery: emit stopped, expect it on events_rx.
    adapter
        .emit("stopped", json!({ "reason": "breakpoint", "threadId": 1 }))
        .await;
    let event = tokio::time::timeout(Duration::from_secs(2), parts.events_rx.recv())
        .await
        .expect("event timeout")
        .expect("channel closed");
    assert_eq!(event.event, "stopped");
    assert_eq!(event.body.unwrap()["reason"], json!("breakpoint"));

    parts.client.shutdown().await;
}

#[tokio::test]
async fn client_times_out_slow_responses() {
    let (transport, _adapter) = FakeAdapter::pair();
    let parts = client::spawn(transport, 16);
    // Never respond; request must time out.
    let err = parts
        .client
        .request(commands::THREADS, Value::Null, Duration::from_millis(100))
        .await
        .unwrap_err();
    assert_eq!(
        err.code,
        tool4d_dap_stdio::core::ErrorCode::DapRequestTimeout
    );
    parts.client.shutdown().await;
}
