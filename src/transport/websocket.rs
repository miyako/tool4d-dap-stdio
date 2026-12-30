use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::Transport;
use super::envelope::{self, EnvelopeMode};
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// WebSocket transport carrying (possibly enveloped) DAP messages as text
/// frames. The exact 4D endpoint path and envelope are Phase-0 questions;
/// the URL and envelope mode are caller-supplied.
pub struct WebSocketTransport {
    stream: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    mode: EnvelopeMode,
}

impl WebSocketTransport {
    pub async fn connect(url: &str, mode: EnvelopeMode) -> Result<Self> {
        let request = url.into_client_request().map_err(|e| {
            BridgeError::new(
                ErrorCode::InvalidArgument,
                format!("invalid WebSocket URL: {e}"),
            )
        })?;
        let (stream, _response) = connect_async(request).await.map_err(|e| {
            let msg = e.to_string();
            if msg.contains("refused") || msg.contains("Connection refused") {
                BridgeError::new(ErrorCode::ConnectionRefused, msg)
            } else if msg.contains("timed out") || msg.contains("timeout") {
                BridgeError::new(ErrorCode::ConnectionTimeout, msg)
            } else {
                BridgeError::new(ErrorCode::WebsocketHandshakeFailed, msg)
            }
        })?;
        Ok(Self { stream, mode })
    }
}

impl Transport for WebSocketTransport {
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            let text = envelope::encode(self.mode, message)?;
            self.stream
                .send(WsMessage::Text(text.into()))
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
        }
    }

    fn recv(&mut self) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_ {
        async move {
            loop {
                match self.stream.next().await {
                    Some(Ok(WsMessage::Text(text))) => {
                        return envelope::decode(self.mode, &text).map(Some);
                    }
                    Some(Ok(WsMessage::Binary(bin))) => {
                        let text = String::from_utf8(bin.to_vec()).map_err(|_| {
                            BridgeError::new(
                                ErrorCode::TransportProtocolError,
                                "binary WebSocket frame is not valid UTF-8",
                            )
                        })?;
                        return envelope::decode(self.mode, &text).map(Some);
                    }
                    Some(Ok(WsMessage::Ping(_))) | Some(Ok(WsMessage::Pong(_))) => continue,
                    Some(Ok(WsMessage::Close(_))) | None => return Ok(None),
                    Some(Ok(WsMessage::Frame(_))) => continue,
                    Some(Err(e)) => {
                        return Err(BridgeError::new(
                            ErrorCode::TransportProtocolError,
                            e.to_string(),
                        ));
                    }
                }
            }
        }
    }

    fn close(&mut self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        async move {
            let _ = self.stream.close(None).await;
            Ok(())
        }
    }
}
