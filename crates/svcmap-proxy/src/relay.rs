use crate::*;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(crate) struct Progress {
    incoming: AtomicU64,
    outgoing: AtomicU64,
    last: AtomicU64,
    start: Instant,
}
pub(crate) async fn relay(
    client: BoxStream,
    guest: BoxStream,
    config: Arc<ProxyConfig>,
    mut event: ServiceObservation,
) {
    let progress = Arc::new(Progress {
        incoming: AtomicU64::new(event.bytes_in),
        outgoing: AtomicU64::new(event.bytes_out),
        last: AtomicU64::new(0),
        start: Instant::now(),
    });
    config.sink.observe(event.clone());
    let (cr, cw) = tokio::io::split(client);
    let (gr, gw) = tokio::io::split(guest);
    let send = pump(
        cr,
        gw,
        &progress.incoming,
        &progress,
        config.definition.limits.max_bytes_per_second,
    );
    let receive = pump(
        gr,
        cw,
        &progress.outgoing,
        &progress,
        config.definition.limits.max_bytes_per_second,
    );
    let transfer = async { tokio::try_join!(send, receive) };
    tokio::pin!(transfer);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let termination = loop {
        tokio::select! {
            _=config.cancel.cancelled()=>break ServiceTermination::Cancelled,
            done=&mut transfer=>break match done {
                Ok(_)=>ServiceTermination::PeerEof,
                Err(error)=>{
                    tracing::debug!(route = %event.route_id, id = event.connection_id, stage = "relay",
                        kind = ?error.kind(), errno = error.raw_os_error(),
                        error = %format_args!("{error:#}"), "service relay failed");
                    ServiceTermination::IoError
                }
            },
            _=tick.tick()=>{
                snapshot(&mut event,&progress);
                if elapsed(&progress).saturating_sub(progress.last.load(Ordering::Relaxed))>=u64::from(config.definition.limits.idle_timeout_secs)*1000 {break ServiceTermination::IdleTimeout;}
                config.sink.observe(event.clone());
            }
        }
    };
    snapshot(&mut event, &progress);
    event.state = ServiceConnectionState::Closed;
    event.termination = Some(termination);
    config.sink.observe(event);
}
fn elapsed(p: &Progress) -> u64 {
    p.start.elapsed().as_millis() as u64
}
fn snapshot(event: &mut ServiceObservation, p: &Progress) {
    event.bytes_in = p.incoming.load(Ordering::Relaxed);
    event.bytes_out = p.outgoing.load(Ordering::Relaxed);
    event.duration_ms = elapsed(p);
}
async fn pump<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    mut read: R,
    mut write: W,
    count: &AtomicU64,
    p: &Progress,
    rate: u64,
) -> io::Result<()> {
    let mut buffer = [0u8; 16384];
    let start = Instant::now();
    let mut total = 0u64;
    loop {
        let size = read.read(&mut buffer).await?;
        if size == 0 {
            write.shutdown().await?;
            return Ok(());
        }
        p.last.store(elapsed(p), Ordering::Relaxed);
        let mut offset = 0;
        while offset < size {
            let n = write.write(&buffer[offset..size]).await?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            offset += n;
            count.fetch_add(n as u64, Ordering::Relaxed);
            p.last.store(elapsed(p), Ordering::Relaxed);
        }
        write.flush().await?;
        total += size as u64;
        let due = Duration::from_secs_f64(total as f64 / rate as f64);
        if let Some(wait) = due.checked_sub(start.elapsed()) {
            tokio::time::sleep(wait).await;
        }
    }
}
pub(crate) fn event(id: u64, route: &str, protocol: ServiceProtocol) -> ServiceObservation {
    ServiceObservation {
        client_address: None,
        hostname: None,
        connection_id: id,
        route_id: route.into(),
        protocol,
        state: ServiceConnectionState::Open,
        bytes_in: 0,
        bytes_out: 0,
        duration_ms: 0,
        termination: None,
        http: None,
    }
}

#[cfg(test)]
#[path = "tests/relay_tests.rs"]
mod tests;
