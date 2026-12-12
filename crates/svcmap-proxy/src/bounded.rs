#![allow(unsafe_code)]
use crate::BoxStream;
use std::future::Future;
use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    time::{Instant, Sleep},
};
struct Bucket {
    remaining: u64,
    reset: Instant,
}
pub struct Bandwidth {
    limit: u64,
    bucket: Mutex<Bucket>,
}
impl Bandwidth {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            bucket: Mutex::new(Bucket {
                remaining: limit,
                reset: Instant::now() + Duration::from_secs(1),
            }),
        }
    }
    fn available(&self) -> io::Result<(usize, Instant)> {
        let mut bucket = self
            .bucket
            .lock()
            .map_err(|_| io::Error::other("bandwidth accounting unavailable"))?;
        let now = Instant::now();
        if now >= bucket.reset {
            bucket.remaining = self.limit;
            bucket.reset = now + Duration::from_secs(1);
        }
        Ok((bucket.remaining.min(16384) as usize, bucket.reset))
    }
    fn charge(&self, n: usize) {
        let Ok(mut bucket) = self.bucket.lock() else {
            return;
        };
        bucket.remaining = bucket.remaining.saturating_sub(n as u64);
    }
}
pub(crate) struct BoundedStream {
    inner: BoxStream,
    budget: Arc<Bandwidth>,
    idle: Duration,
    deadline: Pin<Box<Sleep>>,
    rate: Pin<Box<Sleep>>,
}
impl BoundedStream {
    pub fn wrap(inner: BoxStream, budget: Arc<Bandwidth>, idle: u32) -> BoxStream {
        let idle = Duration::from_secs(idle.into());
        Box::new(Self {
            inner,
            budget,
            idle,
            deadline: Box::pin(tokio::time::sleep(idle)),
            rate: Box::pin(tokio::time::sleep(Duration::ZERO)),
        })
    }
    fn ready(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        if self.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let (available, next) = self.budget.available()?;
        if available > 0 {
            return Poll::Ready(Ok(available));
        }
        self.rate.as_mut().reset(next);
        let _ = self.rate.as_mut().poll(cx);
        Poll::Pending
    }
    fn progress(&mut self, n: usize) {
        if n > 0 {
            self.budget.charge(n);
            self.deadline.as_mut().reset(Instant::now() + self.idle);
        }
    }
}
impl AsyncRead for BoundedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let limit = match self.ready(cx) {
            Poll::Ready(Ok(v)) => v,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending => return Poll::Pending,
        };
        let mut part = buf.take(limit);
        let result = Pin::new(&mut self.inner).poll_read(cx, &mut part);
        let n = part.filled().len();
        if n > 0 {
            unsafe { buf.assume_init(n) };
            buf.advance(n);
            self.progress(n);
        }
        result
    }
}
impl AsyncWrite for BoundedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let limit = match self.ready(cx) {
            Poll::Ready(Ok(v)) => v,
            Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
            Poll::Pending => return Poll::Pending,
        };
        let result = Pin::new(&mut self.inner).poll_write(cx, &bytes[..bytes.len().min(limit)]);
        if let Poll::Ready(Ok(n)) = result {
            self.progress(n);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Poll::Ready(Err(e)) = self.ready(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
