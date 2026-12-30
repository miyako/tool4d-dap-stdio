pub mod content_length;
pub mod envelope;
pub mod framed;
pub mod stdio_transport;
pub mod tcp;
pub mod websocket;

pub use content_length::ContentLengthTransport;
pub use envelope::EnvelopeMode;
pub use framed::FramedTransport;
pub use stdio_transport::{StdioSpec, StdioTransport};
pub use tcp::TcpTransport;
pub use websocket::WebSocketTransport;

use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// A byte/message-level transport carrying DAP messages. The transport
/// adapter owns framing and any 4D-specific envelope; it must not interpret
/// DAP semantics (DESIGN.md §7.3).
///
/// All futures are `Send` so transports can be driven on the multi-threaded
/// runtime.
pub trait Transport: Send {
    /// Send one DAP message to the peer.
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;

    /// Receive the next DAP message. Returns `Ok(None)` on orderly close.
    fn recv(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_;

    /// Close the transport.
    fn close(&mut self) -> impl std::future::Future<Output = Result<()>> + Send + '_;
}

/// Map a socket/connect failure to a stable bridge error.
pub fn map_connect_error(err: &std::io::Error) -> BridgeError {
    match err.kind() {
        std::io::ErrorKind::ConnectionRefused => {
            BridgeError::new(ErrorCode::ConnectionRefused, err.to_string())
        }
        std::io::ErrorKind::TimedOut => {
            BridgeError::new(ErrorCode::ConnectionTimeout, err.to_string())
        }
        _ => BridgeError::new(ErrorCode::ConnectionRefused, err.to_string()),
    }
}
