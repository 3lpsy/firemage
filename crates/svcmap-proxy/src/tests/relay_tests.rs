use super::*;

#[tokio::test]
async fn buffered_last_chunk_reaches_peer_under_backpressure_before_source_eof() {
    let (mut source, relay_read) = tokio::io::duplex(1024);
    let (relay_write, mut peer) = tokio::io::duplex(1);
    // Buffered writers can accept plaintext while their transport cannot write yet.
    let relay_write = tokio::io::BufWriter::with_capacity(1024, relay_write);
    let payload = [42u8; 512];
    source.write_all(&payload).await.unwrap();
    let progress = Progress {
        incoming: AtomicU64::new(0),
        outgoing: AtomicU64::new(0),
        last: AtomicU64::new(0),
        start: Instant::now(),
    };
    let transfer = pump(
        relay_read,
        relay_write,
        &progress.outgoing,
        &progress,
        1_000_000,
    );
    tokio::pin!(transfer);
    let mut received = [0u8; 512];
    tokio::select! {
        result = &mut transfer => panic!("source is still open: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(3), peer.read_exact(&mut received)) => {
            result.expect("last chunk was not flushed").unwrap();
        }
    }
    assert_eq!(received, payload);
    assert_eq!(
        progress.outgoing.load(Ordering::Relaxed),
        payload.len() as u64
    );
    drop(source);
}
