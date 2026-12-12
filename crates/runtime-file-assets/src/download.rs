use sha2::{Digest, Sha256};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::io::{AsyncRead, ReadBuf};

/// One asset as stored: the display filename, the size and sha256 its row records, and the
/// open file, which the caller streams without holding the catalog lock.
pub struct FileAssetDownload {
    pub filename: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub content: VerifiedContent,
}

/// The stored bytes, hashed as they are read. A length or digest that differs from the row
/// ends the read with an error instead of EOF, so a file changed on disk never completes.
pub struct VerifiedContent {
    file: tokio::fs::File,
    hasher: Sha256,
    remaining: u64,
    sha256: String,
    is_verified: bool,
}

impl VerifiedContent {
    pub(crate) fn new(file: std::fs::File, size_bytes: u64, sha256: String) -> Self {
        Self {
            file: tokio::fs::File::from_std(file),
            hasher: Sha256::new(),
            remaining: size_bytes,
            sha256,
            is_verified: false,
        }
    }
}

impl AsyncRead for VerifiedContent {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = &mut *self;
        if this.is_verified || buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let start = buf.filled().len();
        ready!(Pin::new(&mut this.file).poll_read(cx, buf))?;
        let length = buf.filled().len() - start;
        if length == 0 {
            let digest = hex::encode(std::mem::take(&mut this.hasher).finalize());
            if this.remaining != 0 || digest != this.sha256 {
                return Poll::Ready(Err(changed()));
            }
            this.is_verified = true;
            return Poll::Ready(Ok(()));
        }
        if length as u64 > this.remaining {
            // A read that fails must hand back nothing, so drop what this poll appended.
            buf.set_filled(start);
            return Poll::Ready(Err(changed()));
        }
        let read = &buf.filled()[start..];
        this.remaining -= read.len() as u64;
        this.hasher.update(read);
        Poll::Ready(Ok(()))
    }
}

fn changed() -> io::Error {
    io::Error::other("asset contents changed on disk; upload a new asset")
}
