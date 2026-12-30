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
        let mut buf = vec![0u8; 65536];
        // Read one framed message, echo it back verbatim.
        let n = sock.read(&mut buf).await.unwrap();
        sock.write_all(&buf[..n]).await.unwrap();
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
