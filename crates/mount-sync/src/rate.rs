use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One shared transport budget across directions and attachments, with bounded idle credit.
#[derive(Clone)]
pub struct RateLimiter {
    next: Arc<Mutex<Instant>>,
    bytes_per_second: u64,
    context: Arc<Mutex<Option<crate::OperationContext>>>,
}
impl RateLimiter {
    pub fn new(bytes_per_second: u64) -> io::Result<Self> {
        if bytes_per_second == 0 {
            return Err(io::Error::other("mount transfer rate must be positive"));
        }
        let now = Instant::now();
        let burst = burst_duration(bytes_per_second);
        Ok(Self {
            next: Arc::new(Mutex::new(now.checked_sub(burst).unwrap_or(now))),
            bytes_per_second,
            context: Default::default(),
        })
    }
    pub fn set_operation_context(&self, context: Option<crate::OperationContext>) {
        if let Ok(mut current) = self.context.lock() {
            *current = context;
        }
    }
    pub fn reserve(&self, bytes: usize) -> io::Result<Duration> {
        let duration = Duration::from_secs_f64(bytes as f64 / self.bytes_per_second as f64);
        let deadline = {
            let mut next = self
                .next
                .lock()
                .map_err(|_| io::Error::other("mount transfer budget poisoned"))?;
            let now = Instant::now();
            let earliest = now
                .checked_sub(burst_duration(self.bytes_per_second))
                .unwrap_or(now);
            *next = (*next)
                .max(earliest)
                .checked_add(duration)
                .ok_or_else(|| io::Error::other("mount transfer deadline overflow"))?;
            *next
        };
        Ok(deadline.saturating_duration_since(Instant::now()))
    }
    fn context(&self) -> io::Result<Option<crate::OperationContext>> {
        self.context
            .lock()
            .map(|value| value.clone())
            .map_err(|_| io::Error::other("mount rate context poisoned"))
    }
    fn checkpoint(&self) -> io::Result<()> {
        self.context()?
            .map_or(Ok(()), |context| context.checkpoint())
    }
    /// Small debts accumulate; each I/O is capped at 64 KiB and idle credit never exceeds that.
    fn charge(&self, bytes: usize) -> io::Result<()> {
        if bytes == 0 {
            return Ok(());
        }
        let wait = self.reserve(bytes)?;
        let context = self.context()?;
        let until = Instant::now() + wait;
        if let Some(context) = &context {
            context.record_transport(bytes as u64, Duration::ZERO);
        }
        while until > Instant::now() && wait >= Duration::from_millis(10) {
            if let Some(context) = &context {
                context.checkpoint()?;
            }
            let started = Instant::now();
            std::thread::sleep(
                until
                    .saturating_duration_since(started)
                    .min(Duration::from_millis(50)),
            );
            if let Some(context) = &context {
                context.record_transport(0, started.elapsed());
            }
        }
        Ok(())
    }
    fn record_payload(&self, bytes: usize) {
        if let Ok(context) = self.context.lock()
            && let Some(context) = context.as_ref()
        {
            context.record_payload(bytes as u64);
        }
    }
    pub fn reader<R: Read>(&self, inner: R) -> RateReader<R> {
        RateReader {
            inner,
            limiter: self.clone(),
            throttled: true,
        }
    }
    pub fn writer<W: Write>(&self, inner: W) -> RateWriter<W> {
        RateWriter {
            inner,
            limiter: self.clone(),
            throttled: true,
        }
    }
}
pub struct RateReader<R> {
    inner: R,
    limiter: RateLimiter,
    throttled: bool,
}
impl<R> RateReader<R> {
    pub fn with_throttle(mut self, enabled: bool) -> Self {
        self.throttled = enabled;
        self
    }
}
impl<R: Read> Read for RateReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let length = buffer.len().min(65536);
        self.limiter.checkpoint()?;
        let count = self.inner.read(&mut buffer[..length])?;
        self.limiter.record_payload(count);
        if self.throttled {
            self.limiter.charge(count)?;
        }
        Ok(count)
    }
}
pub struct RateWriter<W> {
    inner: W,
    limiter: RateLimiter,
    throttled: bool,
}
impl<W> RateWriter<W> {
    pub fn with_throttle(mut self, enabled: bool) -> Self {
        self.throttled = enabled;
        self
    }
}
impl<W: Write> Write for RateWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let length = buffer.len().min(65536);
        self.limiter.checkpoint()?;
        let count = self.inner.write(&buffer[..length])?;
        self.limiter.record_payload(count);
        if self.throttled {
            self.limiter.charge(count)?;
        }
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
fn burst_duration(rate: u64) -> Duration {
    Duration::from_secs_f64((rate / 10).clamp(1, 65536) as f64 / rate as f64)
}

#[cfg(test)]
#[path = "tests/rate_tests.rs"]
mod tests;
