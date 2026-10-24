use std::time::{Duration, Instant};

/// Each console byte is an emulated UART exit; unbounded, a flood would take the guest's CPU.
const RATE: f64 = 16_384.0;
pub const BURST: f64 = 65_536.0;
/// A spent budget wakes its writer once this much is back, not for every few bytes.
const WAKE: f64 = 2048.0;

/// The serial copy's token bucket: `RATE` bytes a second after a `BURST`. The post-`Done`
/// drain inherits it from the tee, so leftover processes share the same limit.
pub struct Budget {
    tokens: f64,
    refilled: Instant,
}

impl Budget {
    pub fn new() -> Self {
        Self {
            tokens: BURST,
            refilled: Instant::now(),
        }
    }

    /// Whole bytes that may go out now.
    pub fn available(&mut self) -> usize {
        let now = Instant::now();
        let elapsed = now.duration_since(self.refilled).as_secs_f64();
        self.tokens = (self.tokens + elapsed * RATE).min(BURST);
        self.refilled = now;
        self.tokens.max(0.0) as usize
    }

    pub fn spend(&mut self, bytes: usize) {
        self.tokens -= bytes as f64;
    }

    pub fn fill(&mut self) {
        self.tokens = BURST;
        self.refilled = Instant::now();
    }

    /// When a spent budget has `WAKE` bytes again; `None` while it has them.
    pub fn ready_at(&self) -> Option<Instant> {
        (self.tokens < WAKE)
            .then(|| self.refilled + Duration::from_secs_f64((WAKE - self.tokens) / RATE))
    }

    /// Bytes that may go out within `window` from now.
    pub fn within(&self, window: Duration) -> u64 {
        let elapsed = self.refilled.elapsed().as_secs_f64();
        let now = (self.tokens + elapsed * RATE).clamp(0.0, BURST);
        (now + window.as_secs_f64() * RATE) as u64
    }
}
