use crate::Runtime;
use firemage_orm::vms;
use firemage_wire::{LogStream, VmSpec};
use std::{
    fs::OpenOptions,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// States in which a VMM may still be writing the log, so the refresh loop checks its size.
const LIVE: [&str; 6] = [
    "starting", "running", "paused", "ready", "unknown", "stopping",
];

/// Path of rotated segment `n` (1-based) of `stream` in `directory`.
pub(crate) fn segment_path(directory: &Path, stream: LogStream, n: u64) -> PathBuf {
    directory.join(format!("{}.{n}", stream.file_name()))
}

/// Rotated segment numbers of `stream` in `directory`, in directory order.
fn segment_numbers(directory: &Path, stream: LogStream) -> impl Iterator<Item = u64> {
    let prefix = format!("{}.", stream.file_name());
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(move |entry| {
            entry
                .file_name()
                .to_str()?
                .strip_prefix(&prefix)?
                .parse::<u64>()
                .ok()
        })
        .filter(|n| *n > 0)
}

/// Highest segment number of `stream` in `directory`; 0 when nothing has rotated yet.
pub(crate) fn segments(directory: &Path, stream: LogStream) -> u64 {
    segment_numbers(directory, stream).max().unwrap_or(0)
}

/// Lowest segment number of `stream` still kept; 0 when nothing has rotated yet.
pub(crate) fn first_segment(directory: &Path, stream: LogStream) -> u64 {
    segment_numbers(directory, stream).min().unwrap_or(0)
}

/// Deletes the segments of `stream` numbered `last` or lower.
fn prune(directory: &Path, stream: LogStream, last: u64) -> std::io::Result<()> {
    let stale: Vec<u64> = segment_numbers(directory, stream)
        .filter(|n| *n <= last)
        .collect();
    for n in stale {
        if let Err(error) = std::fs::remove_file(segment_path(directory, stream, n))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error);
        }
    }
    Ok(())
}

/// Moves `serial.log` into the next segment once it exceeds `cap` bytes; returns the number.
/// The VMM holds the file as its O_APPEND stdout, so a rename would not redirect it: the
/// bytes are copied out and the file is truncated in place, and the next write lands at 0.
/// Copying repeats until the length is stable; only bytes written between the last pass
/// and the truncate could be missed, a window of microseconds. Only the newest `keep`
/// segments survive, so a chatty guest cannot fill the host's data directory.
pub(crate) fn rotate(directory: &Path, cap: u64, keep: u64) -> anyhow::Result<Option<u64>> {
    let live = directory.join(LogStream::Serial.file_name());
    let mut source = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&live)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let metadata = source.metadata()?;
    anyhow::ensure!(metadata.is_file(), "VM log must be a regular file");
    if metadata.len() <= cap {
        return Ok(None);
    }
    let n = segments(directory, LogStream::Serial) + 1;
    let mut target = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(segment_path(directory, LogStream::Serial, n))?;
    let mut copied = 0;
    loop {
        copied += std::io::copy(&mut source, &mut target)?;
        if source.metadata()?.len() <= copied {
            break;
        }
    }
    target.sync_all()?;
    source.set_len(0)?;
    prune(directory, LogStream::Serial, n.saturating_sub(keep))?;
    Ok(Some(n))
}

impl Runtime {
    /// Directory of the log a VMM writes now: the VM directory, or the latest run of a Job.
    pub(crate) async fn live_log_directory(&self, row: &vms::Model) -> anyhow::Result<PathBuf> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if !spec.kind().is_job() {
            return Ok(self.directory(&row.id));
        }
        let run = self.resolve_run(row, None).await?;
        Ok(self.run_directory(&row.id, &run.id))
    }
    /// Rotates the serial log of a VM the VMM may still write, or has just stopped writing.
    /// Best effort: a failure is logged and never blocks the caller's state change.
    pub(crate) async fn rotate_serial_log(&self, row: &vms::Model) {
        if !LIVE.contains(&row.state.as_str()) {
            return;
        }
        if let Err(error) = self.try_rotate_serial_log(row).await {
            tracing::warn!(vm = %row.id, "serial log rotation failed: {error:#}");
        }
    }
    pub(crate) async fn try_rotate_serial_log(
        &self,
        row: &vms::Model,
    ) -> anyhow::Result<Option<u64>> {
        let directory = self.live_log_directory(row).await?;
        let cap = self.config.serial_max_bytes();
        let keep = self.config.serial_max_segments();
        crate::spawn_blocking_operation(move || rotate(&directory, cap, keep)).await?
    }
}
