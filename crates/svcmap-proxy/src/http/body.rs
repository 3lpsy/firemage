use crate::{EventSink, Lease, ServiceConnectionState, ServiceObservation, ServiceTermination};
use bytes::Bytes;
use hyper::body::{Body, Frame, SizeHint};
use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

pub(super) struct ObservedBody {
    pub inner: hyper::body::Incoming,
    pub idle: std::time::Duration,
    pub deadline: Pin<Box<tokio::time::Sleep>>,
    pub event: ServiceObservation,
    pub incoming: Arc<AtomicU64>,
    pub sink: Arc<dyn EventSink>,
    pub lease: Option<Lease>,
    pub cancel: CancellationToken,
    pub start: Instant,
}
impl Body for ObservedBody {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        use std::future::Future;
        if self.deadline.as_mut().poll(cx).is_ready() {
            self.event.termination = Some(ServiceTermination::IdleTimeout);
            return Poll::Ready(Some(Err(std::io::ErrorKind::TimedOut.into())));
        }
        let result = Pin::new(&mut self.inner).poll_frame(cx).map(|frame| {
            frame.map(|result| {
                let mut frame = result.map_err(std::io::Error::other)?;
                if let Some(trailers) = frame.trailers_mut() {
                    super::headers::clean_trailers(trailers)?;
                }
                Ok(frame)
            })
        });
        if matches!(result, Poll::Ready(Some(Ok(_)))) {
            let idle = self.idle;
            self.deadline
                .as_mut()
                .reset(tokio::time::Instant::now() + idle);
        }

        if let Poll::Ready(Some(Ok(frame))) = &result {
            if let Some(bytes) = frame.data_ref() {
                self.event.bytes_out += bytes.len() as u64;
            }
            self.snapshot();
        }
        if matches!(result, Poll::Ready(Some(Err(_)))) {
            self.event.termination = Some(ServiceTermination::IoError);
        }
        if matches!(result, Poll::Ready(None)) {
            self.event.termination = Some(ServiceTermination::PeerEof);
        }
        result
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
impl ObservedBody {
    fn snapshot(&mut self) {
        self.event.bytes_in = self.incoming.load(Ordering::Relaxed);
        self.event.duration_ms = self.start.elapsed().as_millis() as u64;
        self.sink.observe(self.event.clone());
    }
}
impl Drop for ObservedBody {
    fn drop(&mut self) {
        self.event.state = ServiceConnectionState::Closed;
        if self.inner.is_end_stream() {
            self.event.termination = Some(ServiceTermination::PeerEof);
        }
        if self.event.termination.is_none() {
            self.event.termination = Some(ServiceTermination::Cancelled);
        }
        self.snapshot();
        self.cancel.cancel();
        self.lease.take();
    }
}

pub(super) struct RequestBody {
    pub inner: hyper::body::Incoming,
    pub idle: std::time::Duration,
    pub deadline: Pin<Box<tokio::time::Sleep>>,
    pub incoming: Arc<AtomicU64>,
    pub done: Option<tokio::sync::oneshot::Sender<()>>,
}
impl Body for RequestBody {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        use std::future::Future;
        if self.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Some(Err(std::io::ErrorKind::TimedOut.into())));
        }
        let result = Pin::new(&mut self.inner).poll_frame(cx).map(|frame| {
            frame.map(|result| {
                let mut frame = result.map_err(std::io::Error::other)?;
                if let Some(trailers) = frame.trailers_mut() {
                    super::headers::clean_trailers(trailers)?;
                }
                Ok(frame)
            })
        });
        if matches!(result, Poll::Ready(Some(Ok(_)))) {
            let idle = self.idle;
            self.deadline
                .as_mut()
                .reset(tokio::time::Instant::now() + idle);
        }

        if let Poll::Ready(Some(Ok(frame))) = &result
            && let Some(bytes) = frame.data_ref()
        {
            self.incoming
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }
        if (self.inner.is_end_stream()
            || matches!(result, Poll::Ready(None) | Poll::Ready(Some(Err(_)))))
            && let Some(done) = self.done.take()
        {
            let _ = done.send(());
        }
        result
    }
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
