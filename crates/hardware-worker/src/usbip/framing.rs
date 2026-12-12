use std::collections::VecDeque;

use anyhow::{Result, ensure};
use firemage_usbip_protocol::{DeviceSession, HEADER_BYTES, MAX_FRAME_BYTES};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Duration, Instant},
};

pub(super) struct Reader {
    bytes: Vec<u8>,
    filled: usize,
    inspected: bool,
    started: Option<Instant>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            bytes: vec![0; HEADER_BYTES],
            filled: 0,
            inspected: false,
            started: None,
        }
    }
}

impl Reader {
    // Persist partial reads across select cancellation, validating the header before resizing the buffer.
    pub(super) async fn read(
        &mut self,
        stream: &mut (impl AsyncRead + Unpin),
        session: &DeviceSession,
        host: bool,
    ) -> Result<Option<Vec<u8>>> {
        loop {
            if self.filled == HEADER_BYTES && !self.inspected {
                let length = if host {
                    session.inspect_host_header(&self.bytes)
                } else {
                    session.inspect_guest_header(&self.bytes)
                }?;
                ensure!(
                    length <= MAX_FRAME_BYTES,
                    "raw USB frame exceeds buffer limit"
                );
                self.bytes.resize(length, 0);
                self.inspected = true;
            }
            if self.inspected && self.filled == self.bytes.len() {
                let frame = std::mem::replace(&mut self.bytes, vec![0; HEADER_BYTES]);
                self.filled = 0;
                self.inspected = false;
                self.started = None;
                return Ok(Some(frame));
            }
            let read = stream.read(&mut self.bytes[self.filled..]);
            let count = if let Some(started) = self.started {
                tokio::time::timeout_at(started + Duration::from_secs(30), read).await??
            } else {
                read.await?
            };
            if count == 0 {
                ensure!(self.filled == 0, "raw USB stream ended inside a frame");
                return Ok(None);
            }
            self.started.get_or_insert_with(Instant::now);
            self.filled += count;
        }
    }
}

#[derive(Default)]
pub(super) struct Writer {
    frames: VecDeque<Vec<u8>>,
    offset: usize,
    bytes: usize,
    started: Option<Instant>,
}

impl Writer {
    pub(super) fn is_available(&self) -> bool {
        self.frames.len() < 4 && self.bytes <= MAX_FRAME_BYTES
    }
    pub(super) fn is_pending(&self) -> bool {
        !self.frames.is_empty()
    }

    pub(super) fn push(&mut self, bytes: Vec<u8>) -> Result<()> {
        ensure!(
            self.frames.len() < 4
                && bytes.len() <= MAX_FRAME_BYTES
                && self.bytes + bytes.len() <= MAX_FRAME_BYTES * 2,
            "raw USB output capacity exceeded"
        );
        self.bytes += bytes.len();
        self.frames.push_back(bytes);
        self.started.get_or_insert_with(Instant::now);
        Ok(())
    }

    pub(super) async fn write(&mut self, stream: &mut (impl AsyncWrite + Unpin)) -> Result<usize> {
        let frame = self
            .frames
            .front()
            .ok_or_else(|| anyhow::anyhow!("no pending USB output"))?;
        let count = tokio::time::timeout_at(
            self.started
                .ok_or_else(|| anyhow::anyhow!("USB output has no deadline"))?
                + Duration::from_secs(30),
            stream.write(&frame[self.offset..]),
        )
        .await??;
        ensure!(count > 0, "raw USB stream closed during write");
        self.offset += count;
        if self.offset == frame.len() {
            self.bytes -= frame.len();
            self.frames.pop_front();
            self.offset = 0;
            self.started = self.frames.front().map(|_| Instant::now());
        }
        Ok(count)
    }
}
