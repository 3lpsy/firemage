use crate::Directory;
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream::BoxStream};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// A file written to a catalog temporary and hashed on the way; `Directory::publish` or
/// `replace` moves it into place, and dropping it removes the temporary.
pub struct Staged {
    pub file: tempfile::NamedTempFile,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Bytes refused because they exceed the catalog's maximum; servers answer 413.
#[derive(Debug)]
pub struct TooLarge(pub u64);
impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "file exceeds {} bytes", self.0)
    }
}
impl std::error::Error for TooLarge {}

/// The content of an upload: whole bytes from a local caller, or a request body still arriving.
pub enum Upload {
    Bytes(Bytes),
    Stream(BoxStream<'static, std::io::Result<Bytes>>),
}
impl Upload {
    pub fn stream(body: impl Stream<Item = std::io::Result<Bytes>> + Send + 'static) -> Self {
        Self::Stream(body.boxed())
    }
}
impl From<Vec<u8>> for Upload {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes.into())
    }
}
impl From<Bytes> for Upload {
    fn from(bytes: Bytes) -> Self {
        Self::Bytes(bytes)
    }
}
impl From<String> for Upload {
    fn from(text: String) -> Self {
        Self::Bytes(text.into())
    }
}

/// Writes chunks to a catalog temporary, refusing the first byte past the maximum.
pub(crate) struct Stage {
    temporary: tempfile::NamedTempFile,
    file: tokio::fs::File,
    hash: Sha256,
    size: u64,
    maximum: u64,
}
impl Stage {
    pub(crate) fn new(catalog: &Directory) -> anyhow::Result<Self> {
        let temporary = catalog.temporary()?;
        let file = tokio::fs::File::from_std(temporary.as_file().try_clone()?);
        Ok(Self {
            temporary,
            file,
            hash: Sha256::new(),
            size: 0,
            maximum: catalog.maximum(),
        })
    }
    pub(crate) async fn write(&mut self, chunk: &[u8]) -> anyhow::Result<()> {
        self.size = self
            .size
            .checked_add(chunk.len() as u64)
            .filter(|size| *size <= self.maximum)
            .ok_or(TooLarge(self.maximum))?;
        self.hash.update(chunk);
        self.file.write_all(chunk).await?;
        Ok(())
    }
    /// Syncs the file; `sha256`, when given, must match what was written.
    pub(crate) async fn finish(mut self, sha256: Option<&str>) -> anyhow::Result<Staged> {
        let actual = hex::encode(self.hash.finalize());
        firemage_errors::ensure_valid!(
            sha256.is_none_or(|expected| actual.eq_ignore_ascii_case(expected)),
            "download SHA-256 does not match"
        );
        self.file.flush().await?;
        self.file.sync_all().await?;
        Ok(Staged {
            file: self.temporary,
            size_bytes: self.size,
            sha256: actual,
        })
    }
}

impl Directory {
    /// Stages `upload` beside the catalog without holding any catalog lock: it is hashed as it
    /// arrives and refused with `TooLarge` at the first byte past the maximum.
    pub async fn stage(&self, upload: Upload) -> anyhow::Result<Staged> {
        let mut stage = Stage::new(self)?;
        match upload {
            Upload::Bytes(bytes) => stage.write(&bytes).await?,
            Upload::Stream(mut body) => {
                while let Some(chunk) = body.next().await {
                    stage.write(&chunk?).await?;
                }
            }
        }
        stage.finish(None).await
    }
}
