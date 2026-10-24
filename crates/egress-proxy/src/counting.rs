use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Byte totals of a wrapped stream; readable after the stream is gone, even on abort.
#[derive(Default)]
pub(crate) struct Totals {
    pub read: AtomicU64,
    pub written: AtomicU64,
}

/// AsyncRead/AsyncWrite wrapper counting bytes in both directions.
pub(crate) struct Counted<T> {
    inner: T,
    totals: Arc<Totals>,
}
impl<T> Counted<T> {
    pub fn new(inner: T) -> (Self, Arc<Totals>) {
        let totals = Arc::new(Totals::default());
        (
            Self {
                inner,
                totals: totals.clone(),
            },
            totals,
        )
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for Counted<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &result {
            let n = (buf.filled().len() - before) as u64;
            self.totals.read.fetch_add(n, Ordering::Relaxed);
        }
        result
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for Counted<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &result {
            self.totals.written.fetch_add(*n as u64, Ordering::Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Response body wrapper: counts frame bytes and emits the finished event when the body ends
/// (or is dropped), so bytes and duration cover the whole exchange.
pub(crate) struct CountedBody {
    inner: crate::http::Body,
    bytes: Arc<AtomicU64>,
    done: Option<Box<dyn FnOnce(u64) + Send + Sync>>,
}
impl CountedBody {
    pub fn new(inner: crate::http::Body, done: impl FnOnce(u64) + Send + Sync + 'static) -> Self {
        Self {
            inner,
            bytes: Arc::default(),
            done: Some(Box::new(done)),
        }
    }
    /// Live byte count, readable while the body is still streaming.
    pub fn progress(&self) -> Arc<AtomicU64> {
        self.bytes.clone()
    }
    fn finish(&mut self) {
        if let Some(done) = self.done.take() {
            done(self.bytes.load(Ordering::Relaxed));
        }
    }
}
impl hyper::body::Body for CountedBody {
    type Data = bytes::Bytes;
    type Error = crate::http::BoxError;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let result = Pin::new(&mut self.inner).poll_frame(cx);
        match &result {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    self.bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
                }
            }
            Poll::Ready(_) => self.finish(),
            Poll::Pending => {}
        }
        result
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}
impl Drop for CountedBody {
    fn drop(&mut self) {
        self.finish();
    }
}
