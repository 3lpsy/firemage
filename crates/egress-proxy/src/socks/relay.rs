use anyhow::{Result, ensure};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Duration, Instant},
};

/// One byte budget and activity deadline cover both directions, including a half-closed stream.
pub(super) async fn relay(
    left: impl AsyncRead + AsyncWrite + Unpin,
    right: impl AsyncRead + AsyncWrite + Unpin,
    limits: &firemage_egress_policy::SocksLimits,
) -> Result<()> {
    let (left_read, left_write) = tokio::io::split(left);
    let (right_read, right_write) = tokio::io::split(right);
    let activity = Arc::new(Mutex::new(Instant::now()));
    let remaining = Arc::new(AtomicU64::new(limits.bytes_per_connection));
    let work = async {
        tokio::try_join!(
            pump(left_read, right_write, &activity, &remaining),
            pump(right_read, left_write, &activity, &remaining)
        )?;
        Ok(())
    };
    let expiry = async {
        let idle = Duration::from_secs(u64::from(limits.idle_secs));
        loop {
            let expires = *activity
                .lock()
                .map_err(|_| anyhow::anyhow!("SOCKS activity is unavailable"))?
                + idle;
            tokio::time::sleep_until(expires).await;
            ensure!(
                activity
                    .lock()
                    .map_err(|_| anyhow::anyhow!("SOCKS activity is unavailable"))?
                    .elapsed()
                    < idle,
                "SOCKS idle limit reached"
            );
        }
    };
    tokio::select! { result = work => result, result = expiry => result }
}

#[allow(deprecated, reason = "Support Fedora toolchains before Rust 1.95")]
async fn pump(
    mut reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
    activity: &Mutex<Instant>,
    remaining: &AtomicU64,
) -> Result<()> {
    let mut bytes = [0; 8192];
    loop {
        let length = reader.read(&mut bytes).await?;
        if length == 0 {
            writer.shutdown().await?;
            return Ok(());
        }
        ensure!(
            remaining
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| value
                    .checked_sub(length as u64))
                .is_ok(),
            "SOCKS byte limit reached"
        );
        *activity
            .lock()
            .map_err(|_| anyhow::anyhow!("SOCKS activity is unavailable"))? = Instant::now();
        writer.write_all(&bytes[..length]).await?;
        *activity
            .lock()
            .map_err(|_| anyhow::anyhow!("SOCKS activity is unavailable"))? = Instant::now();
    }
}
