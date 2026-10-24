use crate::backend::Backend;
use base64::Engine;
use firemage_wire::{LogPage, LogStream};
use std::io::Write;

/// Incremental reader of one VM log: each `pump` writes the bytes after the last offset to
/// stdout and restarts from the beginning when the file shrank or rotated (noted on stderr).
pub struct LogTail {
    stream: Option<LogStream>,
    run: Option<String>,
    offset: u64,
    /// Segment count of the last page; `None` until one was read.
    segments: Option<u64>,
}
impl LogTail {
    pub fn new(stream: Option<LogStream>, run: Option<&str>) -> Self {
        Self {
            stream,
            run: run.map(str::to_owned),
            offset: 0,
            segments: None,
        }
    }
    /// Starts after what the log already holds (a Persistent serial log spans boots).
    pub async fn skip_existing(&mut self, backend: &Backend, id: &str) {
        if let Ok(page) = backend
            .read_log(id, self.run.as_deref(), self.stream, None, None)
            .await
        {
            self.offset = page.offset;
            self.segments = Some(page.segments);
        }
    }
    /// One poll. A rotation is detected by the segment count as well as `reset`, so a live
    /// file that already refilled past the old offset is still re-read from its start.
    pub async fn pump(&mut self, backend: &Backend, id: &str) -> anyhow::Result<()> {
        for _ in 0..2 {
            let page = backend
                .read_log(
                    id,
                    self.run.as_deref(),
                    self.stream,
                    Some(self.offset),
                    None,
                )
                .await?;
            let rotated = self.segments.is_some_and(|known| page.segments > known);
            self.segments = Some(page.segments);
            if rotated {
                eprintln!(
                    "{} rotated; earlier output is in segment {}",
                    page.stream.file_name(),
                    page.segments
                );
            } else if !page.reset {
                write(&bytes(&page))?;
                self.offset = page.offset;
                return Ok(());
            }
            self.offset = 0;
        }
        Ok(())
    }
}

/// The raw log bytes of a page; base64 keeps escape sequences and split UTF-8 intact.
pub fn bytes(page: &LogPage) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(&page.base64)
        .unwrap_or_default()
}

pub fn write(bytes: &[u8]) -> anyhow::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut out = std::io::stdout().lock();
    out.write_all(bytes)?;
    Ok(out.flush()?)
}
