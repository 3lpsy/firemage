use super::state::Counts;
use firemage_egress_proxy::{BrokerConnection, BrokerHandler};
use firemage_hardware_worker::WorkerHandle;
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, atomic::Ordering},
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::Semaphore,
};

pub(super) struct Relay {
    pub vm: String,
    pub run: Option<String>,
    pub generation: u64,
    pub worker: Arc<WorkerHandle>,
    pub counts: Arc<Counts>,
    pub host_permits: Arc<Semaphore>,
}
impl BrokerHandler for Relay {
    fn serve(&self, connection: BrokerConnection) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let valid = self.vm == connection.vm
            && self.run == connection.run
            && self.generation == connection.generation;
        let worker = self.worker.clone();
        let counts = self.counts.clone();
        let host = self.host_permits.clone();
        Box::pin(async move {
            if !valid || !worker.is_running() {
                return;
            }
            let Ok(_vm_permit) = counts.permits.clone().try_acquire_owned() else {
                return;
            };
            let Ok(_host_permit) = host.try_acquire_owned() else {
                return;
            };
            let Ok((parent, child)) = std::os::unix::net::UnixStream::pair() else {
                return;
            };
            if parent.set_nonblocking(true).is_err() {
                return;
            }
            let Ok(mut parent) = tokio::net::UnixStream::from_std(parent) else {
                return;
            };
            counts.active.fetch_add(1, Ordering::Relaxed);
            let _active = Active(counts.clone());
            let mut guest = Measured::new(connection.stream, counts);
            let mut transfer = tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut guest, &mut parent).await;
            });
            let _transfer_guard = Abort(transfer.abort_handle());
            let cancel = connection.cancel.child_token();
            let _cancel_guard = cancel.clone().drop_guard();
            let served = worker.serve_unix(child, cancel.clone());
            tokio::pin!(served);
            tokio::select! {
                _ = &mut served => { transfer.abort(); let _ = transfer.await; },
                _ = &mut transfer => { cancel.cancel(); let _ = served.await; },
                _ = connection.cancel.cancelled() => {
                    cancel.cancel(); transfer.abort(); let _ = transfer.await; let _ = served.await;
                },
            }
        })
    }
}
struct Active(Arc<Counts>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}
pub(super) struct Measured {
    stream: tokio::net::TcpStream,
    counts: Arc<Counts>,
}
impl Measured {
    pub fn new(stream: tokio::net::TcpStream, counts: Arc<Counts>) -> Self {
        Self { stream, counts }
    }
}
impl AsyncRead for Measured {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let result = Pin::new(&mut self.stream).poll_read(cx, buffer);
        self.counts
            .up
            .fetch_add((buffer.filled().len() - before) as u64, Ordering::Relaxed);
        result
    }
}
impl AsyncWrite for Measured {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, data);
        if let Poll::Ready(Ok(count)) = &result {
            self.counts.down.fetch_add(*count as u64, Ordering::Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

struct Abort(tokio::task::AbortHandle);
impl Drop for Abort {
    fn drop(&mut self) {
        self.0.abort();
    }
}
