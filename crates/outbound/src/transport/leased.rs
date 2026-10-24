use super::Stream;
use crate::CredentialLease;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

struct LeasedStream {
    stream: Stream,
    is_revoked: bool,
    expires_at: Option<std::time::Instant>,
    revoked: Pin<Box<dyn Future<Output = ()> + Send>>,
}
impl LeasedStream {
    fn check(&mut self, cx: &mut Context<'_>) -> std::io::Result<()> {
        if self.is_revoked
            || self
                .expires_at
                .is_some_and(|deadline| deadline <= std::time::Instant::now())
            || self.revoked.as_mut().poll(cx).is_ready()
        {
            self.is_revoked = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "proxy credentials expired or changed",
            ));
        }
        Ok(())
    }
}
impl AsyncRead for LeasedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}
impl AsyncWrite for LeasedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, data)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.check(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
pub(super) fn with_lease(stream: Stream, lease: Option<CredentialLease>) -> Stream {
    match lease {
        Some(lease) => Box::new(LeasedStream {
            stream,
            is_revoked: false,
            expires_at: lease.expires_at(),
            revoked: Box::pin(async move { lease.revoked().await }),
        }),
        None => stream,
    }
}
