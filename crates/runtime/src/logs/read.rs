use crate::Runtime;
use base64::Engine;
use firemage_wire::{LogPage, LogStream};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const WINDOW: u64 = 1024 * 1024;
/// Bytes of a log's end searched for `last_line`.
const LAST_LINE_WINDOW: u64 = 4096;

impl Runtime {
    /// Reads one window of a VM log. Jobs read from a run directory (latest by default),
    /// Persistent VMs from the VM directory. No `stream` picks `serial.log`, or the legacy
    /// `console.log` when only that exists. `offset = None` returns the last MiB. `segment`
    /// N reads the rotated `serial.log.N` instead of the live file (0 or absent).
    pub async fn read_log(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
        stream: Option<LogStream>,
        offset: Option<u64>,
        segment: Option<u64>,
    ) -> anyhow::Result<LogPage> {
        let directory = self.log_directory(owner, id, run).await?;
        let legacy_available = directory.join(LogStream::Legacy.file_name()).is_file();
        let stream = stream.unwrap_or_else(|| {
            if !directory.join(LogStream::Serial.file_name()).is_file() && legacy_available {
                LogStream::Legacy
            } else {
                LogStream::Serial
            }
        });
        let path = match segment.filter(|n| *n > 0) {
            Some(n) => {
                let path = super::segment_path(&directory, stream, n);
                if tokio::fs::symlink_metadata(&path).await.is_err() {
                    return Err(firemage_queries::NotFound("log segment").into());
                }
                path
            }
            None => directory.join(stream.file_name()),
        };
        let (bytes, offset, reset) = tail(&path, offset).await?;
        let stderr = if stream == LogStream::Firecracker {
            tail(&directory.join("firecracker-stderr.log"), None)
                .await?
                .0
        } else {
            Vec::new()
        };
        Ok(LogPage {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
            offset,
            reset,
            stream,
            legacy_available,
            segments: super::segments(&directory, stream),
            first_segment: super::first_segment(&directory, stream),
        })
    }
}

/// Bytes from `offset` (or the last MiB), the next offset, and whether the file shrank.
async fn tail(path: &Path, offset: Option<u64>) -> anyhow::Result<(Vec<u8>, u64, bool)> {
    let mut file = match tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .await
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Vec::new(), 0, offset.is_some_and(|value| value > 0)));
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata().await?;
    anyhow::ensure!(metadata.is_file(), "VM log must be a regular file");
    let reset = offset.is_some_and(|value| value > metadata.len());
    let start = offset
        .filter(|_| !reset)
        .unwrap_or_else(|| metadata.len().saturating_sub(WINDOW));
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut bytes = Vec::new();
    file.take(WINDOW).read_to_end(&mut bytes).await?;
    let next = start + bytes.len() as u64;
    Ok((bytes, next, reset))
}

/// The last non-empty line of a process log such as `firecracker-stderr.log`, for start errors:
/// controls replaced, credentials masked, cut to 512 bytes. Opens without following links or
/// blocking.
pub(crate) fn last_line(path: &Path) -> Option<String> {
    firemage_logging::file_tail(path, 1, LAST_LINE_WINDOW)
        .ok()?
        .pop()
}
