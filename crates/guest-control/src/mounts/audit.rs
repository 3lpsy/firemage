use std::{io::Read, path::Path, sync::OnceLock, time::Duration};

static INTERVAL: OnceLock<Duration> = OnceLock::new();

/// Takes the host's audit interval from `mount-audit-seconds` beside the seeded `config`; a
/// missing or invalid file keeps the default.
pub(crate) fn load(config: &Path) {
    let Some(path) = config
        .parent()
        .map(|parent| parent.join("mount-audit-seconds"))
    else {
        return;
    };
    let mut text = String::new();
    let interval = std::fs::File::open(path)
        .and_then(|file| file.take(32).read_to_string(&mut text))
        .ok()
        .and_then(|_| text.trim().parse().ok())
        .and_then(|seconds| firemage_mount_types::audit_interval(seconds).ok());
    if let Some(interval) = interval {
        let _ = INTERVAL.set(interval);
    }
}

pub(super) fn interval() -> Duration {
    INTERVAL
        .get()
        .copied()
        .unwrap_or(firemage_mount_types::DEFAULT_AUDIT_INTERVAL)
}
