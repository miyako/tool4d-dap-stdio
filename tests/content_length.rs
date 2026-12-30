use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tool4d_dap_stdio::dap::message::MessageKind;
use tool4d_dap_stdio::dap::Message;
use tool4d_dap_stdio::transport::ContentLengthTransport;
use tool4d_dap_stdio::transport::{EnvelopeMode, Transport};

async fn echo_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let handle = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // Read one complete framed message (headers + declared body),
        // then echo it back verbatim.
        let mut buf = Vec::with_capacity(8192);
        let mut chunk = [0u8; 8192];
        let mut header_end = None;
        let mut content_length = 0usize;
        while header_end.is_none() || buf.len() < header_end.unwrap() + content_length {
            let n = sock.read(&mut chunk).await.unwrap();
            assert!(n > 0, "connection closed mid-message");
            buf.extend_from_slice(&chunk[..n]);
            if header_end.is_none() {
                if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let header = String::from_utf8_lossy(&buf[..pos]);
                    for line in header.lines() {
                        if let Some(rest) = line.strip_prefix("Content-Length:") {
                            content_length = rest.trim().parse().unwrap();
                        }
                    }
                }
            }
        }
        sock.write_all(&buf).await.unwrap();
        sock.flush().await.unwrap();
    });
    (addr, handle)
}

#[tokio::test]
async fn content_length_roundtrip() {
    let (addr, server) = echo_server().await;
    let stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
    let (r, w) = tokio::io::split(stream);
    let mut transport = ContentLengthTransport::new(r, w, EnvelopeMode::Raw);

    let request = Message::request(1, "initialize", json!({"adapterID": "test"}));
    transport.send(&request).await.unwrap();

    // The echo server returns the exact bytes; recv must parse them.
    let msg = transport.recv().await.unwrap().expect("expected message");
    assert_eq!(msg.seq, 1);
    assert_eq!(msg.kind, MessageKind::Request);
    assert_eq!(msg.command.as_deref(), Some("initialize"));
    server.await.unwrap();
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

#[tokio::test]
async fn content_length_eof_returns_none() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let server = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        drop(sock); // close immediately
    });
    let stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
    let (r, w) = tokio::io::split(stream);
    let mut transport = ContentLengthTransport::new(r, w, EnvelopeMode::Raw);
    // Give the server a moment to close.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let msg = transport.recv().await.unwrap();
    assert!(msg.is_none());
    server.await.unwrap();
}
