use crate::Runtime;
use base64::Engine;
use firemage_wire::{LogPage, LogStream};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const WINDOW: u64 = 1024 * 1024;

impl Runtime {
    /// Reads one window of a VM log. Jobs read from a run directory (latest by default),
    /// Persistent VMs from the VM directory. No `stream` picks `serial.log`, or the legacy
    /// `console.log` when only that exists. `offset = None` returns the last MiB.
    pub async fn read_log(
        &self,
        owner: &str,
        id: &str,
        run: Option<&str>,
        stream: Option<LogStream>,
        offset: Option<u64>,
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
        let (bytes, offset, reset) = tail(&directory.join(stream.file_name()), offset).await?;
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
