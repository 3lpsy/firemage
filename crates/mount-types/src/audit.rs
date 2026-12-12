use std::time::Duration;

/// How often a watched tree re-hashes every file, catching what inotify cannot report: writes
/// through a shared mapping, writes through a hard link outside the tree and lost events.
pub const DEFAULT_AUDIT_INTERVAL: Duration = Duration::from_secs(300);

/// The audit interval for `seconds`, which must lie between 30 seconds and one day.
pub fn audit_interval(seconds: u64) -> Result<Duration, String> {
    if (30..=86_400).contains(&seconds) {
        Ok(Duration::from_secs(seconds))
    } else {
        Err("mount audit interval must be 30..86400 seconds".into())
    }
}
