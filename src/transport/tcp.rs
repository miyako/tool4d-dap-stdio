use tokio::io::{ReadHalf, WriteHalf};
use tokio::net::TcpStream;

use super::content_length::ContentLengthTransport;
use super::envelope::EnvelopeMode;
use super::framed::FramedTransport;
use super::Transport;
use crate::core::errors::Result;
use crate::dap::Message;

/// TCP transport with selectable framing.
///
/// `tcp` (Content-Length) is the framing the real 4D Server speaks on its
/// `--dap` endpoint; `tcp-lines` preserves the JSON-lines hypothesis.
pub enum TcpTransport {
    /// Standard DAP `Content-Length` framing.
    ContentLength(ContentLengthTransport<ReadHalf<TcpStream>, WriteHalf<TcpStream>>),
    /// Newline-delimited JSON (Phase-0 fallback hypothesis).
    Lines(FramedTransport<ReadHalf<TcpStream>, WriteHalf<TcpStream>>),
}

impl TcpTransport {
    /// Connect to `addr` and wrap the stream in the requested framing.
    pub async fn connect(
        addr: &str,
        content_length: bool,
        mode: EnvelopeMode,
    ) -> std::io::Result<Self> {
        let stream = TcpStream::connect(addr).await?;
        let (r, w) = tokio::io::split(stream);
        Ok(if content_length {
            Self::ContentLength(ContentLengthTransport::new(r, w, mode))
        } else {
            Self::Lines(FramedTransport::new(r, w, mode))
        })
    }
}

impl Transport for TcpTransport {
    fn send<'a>(
        &'a mut self,
        message: &'a Message,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            match self {
                Self::ContentLength(t) => t.send(message).await,
                Self::Lines(t) => t.send(message).await,
            }
        }
    }

    fn recv(
        &mut self,
    ) -> impl std::future::Future<Output = Result<Option<Message>>> + Send + '_ {
        async move {
            match self {
                Self::ContentLength(t) => t.recv().await,
                Self::Lines(t) => t.recv().await,
            }
        }
    }

    fn close(&mut self) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        async move {
            match self {
                Self::ContentLength(t) => t.close().await,
                Self::Lines(t) => t.close().await,
            }
        }
    }
}
