use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use super::envelope::{self, EnvelopeMode};
use super::{Transport, map_connect_error};
use crate::core::errors::{BridgeError, ErrorCode, Result};
use crate::dap::Message;

/// Maximum accepted `Content-Length` for one DAP message.
const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
/// Bound on accumulated header bytes before `\r\n\r\n`.
const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Content-Length framed transport over any async byte stream pair.
///
/// This is the framing used by VS Code's debug adapter protocol over TCP
/// (`Content-Length: N\r\n\r\n<body>`), which the 4D Remote Debugger speaks
/// on its `--dap` TCP endpoint (confirmed against the 4d-debugger VS Code
/// extension, Phase 0).
pub struct ContentLengthTransport<R, W> {
    reader: BufReader<R>,
    writer: W,
    mode: EnvelopeMode,
}

impl<R, W> ContentLengthTransport<R, W>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    pub fn new(reader: R, writer: W, mode: EnvelopeMode) -> Self {
        Self {
            reader: BufReader::new(reader),
            writer,
            mode,
        }
    }
}

impl<R, W> Transport for ContentLengthTransport<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            let body = envelope::encode(self.mode, message)?;
            let header = format!("Content-Length: {}\r\n\r\n", body.len());
            self.writer
                .write_all(header.as_bytes())
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
            self.writer
                .write_all(body.as_bytes())
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))?;
            self.writer
                .flush()
                .await
                .map_err(|e| BridgeError::new(ErrorCode::TransportProtocolError, e.to_string()))
        }
    }

    fn recv(&mut self) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_ {
        async move {
            let len = match self.read_content_length().await? {
                Some(l) => l,
                None => return Ok(None),
            };
            let mut body = vec![0u8; len];
            self.reader
                .read_exact(&mut body)
                .await
                .map_err(|e| map_connect_error(&e))?;
            let text = String::from_utf8_lossy(&body);
            envelope::decode(self.mode, text.trim()).map(Some)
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

impl<R, W> ContentLengthTransport<R, W>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    /// Read headers up to `\r\n\r\n` and return the declared body length.
    /// Returns `Ok(None)` on clean EOF before any header bytes.
    async fn read_content_length(&mut self) -> Result<Option<usize>> {
        let mut header = Vec::with_capacity(256);
        let mut byte = [0u8; 1];
        loop {
            let n = self
                .reader
                .read(&mut byte)
                .await
                .map_err(|e| map_connect_error(&e))?;
            if n == 0 {
                if header.is_empty() {
                    return Ok(None);
                }
                return Err(BridgeError::new(
                    ErrorCode::TransportProtocolError,
                    "connection closed mid-header",
                ));
            }
            header.push(byte[0]);
            if header.len() > MAX_HEADER_BYTES {
                return Err(BridgeError::new(
                    ErrorCode::TransportProtocolError,
                    "DAP header too large",
                ));
            }
            if header.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&header);
        let mut len = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Content-Length:") {
                len = rest.trim().parse::<usize>().ok();
            }
        }
        let len = len.ok_or_else(|| {
            BridgeError::new(
                ErrorCode::TransportProtocolError,
                "missing Content-Length header",
            )
        })?;
        if len > MAX_MESSAGE_BYTES {
            return Err(BridgeError::new(
                ErrorCode::TransportProtocolError,
                "DAP message exceeds size limit",
            ));
        }
        Ok(Some(len))
    }
}
