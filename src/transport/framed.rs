use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use super::envelope::{self, EnvelopeMode};
use super::{map_connect_error, Transport};
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// Newline-delimited framed transport over any async byte stream pair.
///
/// Used for raw-TCP DAP and for stdio transports where the peer speaks
/// JSON-lines. Each line carries one (possibly enveloped) DAP message.
pub struct FramedTransport<R, W> {
    reader: tokio::io::Lines<BufReader<R>>,
    writer: W,
    mode: EnvelopeMode,
}

impl<R, W> FramedTransport<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    pub fn new(reader: R, writer: W, mode: EnvelopeMode) -> Self {
        Self {
            reader: BufReader::new(reader).lines(),
            writer,
            mode,
        }
    }
}

impl<R, W> Transport for FramedTransport<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            let line = envelope::encode(self.mode, message)?;
            self.writer
                .write_all(line.as_bytes())
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
            self.writer
                .write_all(b"\n")
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
            self.writer
                .flush()
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
        }
    }

    fn recv(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_ {
        async move {
            loop {
                match self.reader.next_line().await {
                    Ok(Some(line)) => {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        return envelope::decode(self.mode, line).map(Some);
                    }
                    Ok(None) => return Ok(None),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        return Err(map_connect_error(&e));
                    }
                }
            }
        }
    }

    fn close(&mut self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        async move {
            self.writer
                .shutdown()
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
        }
    }
}
