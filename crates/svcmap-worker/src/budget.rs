use std::{
    io,
    time::{Duration, Instant},
};
pub(crate) struct ReceiveBudget {
    limit: u64,
    bytes: u64,
    messages: u32,
    start: Instant,
}
impl ReceiveBudget {
    pub fn new(bandwidth: u64, connections: u32) -> Self {
        Self {
            limit: bandwidth
                .saturating_mul(2)
                .saturating_add(u64::from(connections) * 2048 + 65536),
            bytes: 0,
            messages: 0,
            start: Instant::now(),
        }
    }
    pub fn charge(&mut self, bytes: usize) -> io::Result<()> {
        if self.start.elapsed() >= Duration::from_secs(1) {
            self.bytes = 0;
            self.messages = 0;
            self.start = Instant::now();
        }
        self.bytes = self.bytes.saturating_add(bytes as u64);
        self.messages += 1;
        if self.bytes > self.limit || self.messages > 8192 {
            return Err(io::Error::other("service control rate limit exceeded"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn control_bytes_are_bounded_before_json_decoding() {
        let mut budget = ReceiveBudget::new(1024, 1);
        assert!(budget.charge(32 * 1024).is_ok());
        assert!(budget.charge(32 * 1024).is_ok());
        assert!(budget.charge(32 * 1024).is_err());
    }
}
