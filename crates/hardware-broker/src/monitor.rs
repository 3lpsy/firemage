use firemage_hardware_types::{HardwareMethod, HardwareOperation, HardwareVerdict};
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Host-measured metadata only. The runtime adds owner, VM, run and generation.
#[derive(Clone, Debug)]
pub struct HardwareActivity {
    pub device_id: Option<uuid::Uuid>,
    pub method: HardwareMethod,
    pub operation: HardwareOperation,
    pub port: Option<u16>,
    pub verdict: HardwareVerdict,
    pub started_at_ms: i64,
    pub duration_ms: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
}
pub trait HardwareSink: Send + Sync {
    fn record(&self, activity: HardwareActivity);
    fn opened(&self, _device: uuid::Uuid) {}
    fn closed(&self, _device: uuid::Uuid) {}
}
pub(crate) struct Activity {
    pub value: HardwareActivity,
    pub sink: Option<Arc<dyn HardwareSink>>,
    start: Instant,
}
impl Activity {
    pub fn new(
        sink: Option<Arc<dyn HardwareSink>>,
        method: HardwareMethod,
        operation: HardwareOperation,
        device_id: Option<uuid::Uuid>,
        port: Option<u16>,
    ) -> Self {
        Self {
            sink,
            start: Instant::now(),
            value: HardwareActivity {
                device_id,
                method,
                operation,
                port,
                verdict: HardwareVerdict::Allowed,
                started_at_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .min(i64::MAX as u128) as i64,
                duration_ms: 0,
                bytes_up: 0,
                bytes_down: 0,
            },
        }
    }
}
impl Drop for Activity {
    fn drop(&mut self) {
        self.value.duration_ms = self.start.elapsed().as_millis().min(u64::MAX as u128) as u64;
        if let Some(sink) = &self.sink {
            sink.record(self.value.clone());
        }
    }
}
pub(crate) struct MeasuredStream {
    pub inner: firemage_hardware_usbmuxd::Stream,
    pub activity: Activity,
    pub fence: crate::HardwareFence,
}
impl AsyncRead for MeasuredStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buffer);
        self.activity.value.bytes_down = self
            .activity
            .value
            .bytes_down
            .saturating_add((buffer.filled().len() - before) as u64);
        if matches!(result, Poll::Ready(Err(_))) {
            self.activity.value.verdict = HardwareVerdict::Failed;
        }
        result
    }
}
impl AsyncWrite for MeasuredStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
        if let Poll::Ready(Ok(count)) = &result {
            self.activity.value.bytes_up =
                self.activity.value.bytes_up.saturating_add(*count as u64);
        }
        if matches!(result, Poll::Ready(Err(_))) {
            self.activity.value.verdict = HardwareVerdict::Failed;
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
impl Drop for MeasuredStream {
    fn drop(&mut self) {
        if let (Some(sink), Some(device)) = (&self.activity.sink, self.activity.value.device_id) {
            sink.closed(device);
        }
        if self.fence.ensure_open().is_err() {
            self.activity.value.verdict = HardwareVerdict::Revoked;
        }
    }
}
