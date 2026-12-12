//! Polling with a deadline that also honours a stop request from the guest lane.

use anyhow::bail;
use std::time::{Duration, Instant};

const INTERVAL: Duration = Duration::from_millis(200);

/// Polls `probe` until it yields a value, failing after `timeout` or on a stop request.
pub fn until<T>(
    description: &str,
    timeout: Duration,
    mut probe: impl FnMut() -> anyhow::Result<Option<T>>,
) -> anyhow::Result<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if crate::lane::is_stop_requested() {
            bail!("stopped while waiting for {description}");
        }
        if let Some(value) = probe()? {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            bail!(
                "timed out after {} s waiting for {description}",
                timeout.as_secs()
            );
        }
        std::thread::sleep(INTERVAL);
    }
}

/// As [`until`] for a condition.
pub fn condition(
    description: &str,
    timeout: Duration,
    mut probe: impl FnMut() -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    until(description, timeout, || Ok(probe()?.then_some(())))
}
