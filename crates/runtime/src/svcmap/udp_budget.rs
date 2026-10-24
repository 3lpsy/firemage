pub(crate) struct Budget {
    started: std::time::Instant,
    bytes: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            started: std::time::Instant::now(),
            bytes: 0,
        }
    }
}
impl Budget {
    pub fn is_within_rate(&mut self, length: usize, maximum: u64) -> bool {
        if self.started.elapsed() >= std::time::Duration::from_secs(1) {
            self.started = std::time::Instant::now();
            self.bytes = 0;
        }
        let charge = (length as u64).max(64);
        if self.bytes.saturating_add(charge) > maximum {
            return false;
        }
        self.bytes += charge;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aggregate_budget_counts_both_directions_and_small_packets() {
        let mut budget = Budget::default();
        assert!(budget.is_within_rate(100, 256));
        assert!(budget.is_within_rate(100, 256));
        assert!(!budget.is_within_rate(1, 256));
        budget.started -= std::time::Duration::from_secs(1);
        assert!(budget.is_within_rate(1, 256));
    }
}
