use crate::HttpRule;
use std::{ops::RangeInclusive, time::Duration};

/// Header wait when a rule sets no `timeout_secs`.
pub const DEFAULT_UPSTREAM_TIMEOUT_SECS: u32 = 120;
/// Accepted `timeout_secs` values.
pub const UPSTREAM_TIMEOUT_SECS: RangeInclusive<u32> = 1..=3600;

impl HttpRule {
    /// Response-header wait for HTTP, or the complete pre-upgrade WebSocket budget.
    pub fn upstream_timeout(&self) -> Duration {
        Duration::from_secs(u64::from(
            self.timeout_secs.unwrap_or(DEFAULT_UPSTREAM_TIMEOUT_SECS),
        ))
    }
}
