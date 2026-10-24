use super::{
    Lease, Source,
    leases::{Leases, Locks},
    marks,
};
use anyhow::Context;
use firemage_catalog_files::Directory;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::Path,
    sync::{Arc, Mutex},
};

/// Largest marker file per source, far above any real repository's blob count.
pub(super) const MAX_MARKS: u64 = 16 * 1024 * 1024;

/// Content-addressed OCI blobs shared by every pull on the host. A blob named `<hex>` always
/// hashes to `sha256:<hex>`, and a pull reuses it only when its own source marked it.
#[derive(Clone)]
pub struct Cache(pub(super) Arc<Shared>);

pub(super) struct Shared {
    pub blobs: Directory,
    pub sources: Directory,
    pub max_bytes: u64,
    pub leases: Leases,
    pub locks: Locks,
    /// Held to write a marker and by prune's marker sweep, so neither loses the other's work.
    pub marks: Mutex<()>,
    pub prune: Mutex<()>,
}

impl Cache {
    /// Opens or creates the store and removes interrupted downloads, so open it before any pull.
    pub fn open(path: &Path, max_bytes: u64) -> anyhow::Result<Self> {
        let path = std::path::absolute(path)?;
        let blobs = Directory::open(&path.join("blobs").join("sha256"), 0, u64::MAX)
            .context("open the OCI cache blob directory")?;
        let sources = Directory::open(&path.join("sources"), 0, MAX_MARKS)
            .context("open the OCI cache source directory")?;
        blobs.sweep_temporaries()?;
        sources.sweep_temporaries()?;
        Ok(Self(Arc::new(Shared {
            blobs,
            sources,
            max_bytes,
            leases: Leases::default(),
            locks: Locks::default(),
            marks: Mutex::default(),
            prune: Mutex::default(),
        })))
    }
    pub fn max_bytes(&self) -> u64 {
        self.0.max_bytes
    }
    pub(crate) fn lease(&self, digest: &str) -> Lease {
        Lease::new(self, digest)
    }
    /// Exclusive use of one digest from one source, held to check, download, publish and mark.
    pub(crate) async fn slot(&self, source: &Source, digest: &str) -> anyhow::Result<Slot> {
        crate::registry::ensure_digest(digest)?;
        let guard = self.0.locks.acquire(source.key(), digest).await;
        Ok(Slot {
            cache: self.clone(),
            source: source.clone(),
            digest: digest.to_owned(),
            _guard: guard,
        })
    }
}

pub(crate) struct Slot {
    cache: Cache,
    source: Source,
    digest: String,
    _guard: tokio::sync::OwnedMutexGuard<()>,
}

impl Slot {
    fn name(&self) -> &str {
        &self.digest["sha256:".len()..]
    }
    /// The published blob when this source served it before.
    fn marked_blob(&self) -> anyhow::Result<Option<File>> {
        if !marks::is_marked(&self.cache.0.sources, &self.source, &self.digest)? {
            return Ok(None);
        }
        match self.cache.0.blobs.file(self.name()) {
            Ok(file) => Ok(Some(file)),
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }
    pub(crate) fn is_marked(&self) -> anyhow::Result<bool> {
        Ok(self.marked_blob()?.is_some())
    }
    /// A cached document of at most `max` bytes, verified on read. A larger blob is never read,
    /// and a corrupt one is evicted; both are misses that the caller fetches again.
    pub(crate) fn document(&self, max: u64) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(file) = self.marked_blob()? else {
            return Ok(None);
        };
        if file.metadata()?.len() > max {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        (&file).take(max + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Ok(None);
        }
        if !is_digest_of(&bytes, &self.digest) {
            self.evict()?;
            return Ok(None);
        }
        touch(&file);
        Ok(Some(bytes))
    }
    /// A cached layer of `size` bytes, hashed before any decompression; a corrupt one is evicted.
    pub(crate) async fn layer(&self, size: u64) -> anyhow::Result<Option<File>> {
        let Some(file) = self.marked_blob()? else {
            return Ok(None);
        };
        if file.metadata()?.len() != size {
            return Ok(None);
        }
        let digest = self.digest.clone();
        let (file, is_intact) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let mut file = file;
            let is_intact = hash_file(&mut file)? == digest;
            file.rewind()?;
            Ok((file, is_intact))
        })
        .await
        .context("OCI cache verification worker failed")??;
        if !is_intact {
            self.evict()?;
            return Ok(None);
        }
        touch(&file);
        Ok(Some(file))
    }
    pub(crate) fn temporary(&self) -> anyhow::Result<tempfile::NamedTempFile> {
        self.cache.0.blobs.temporary()
    }
    /// Publishes document bytes and marks them for this source.
    pub(crate) async fn store(&self, bytes: &[u8]) -> anyhow::Result<()> {
        anyhow::ensure!(
            is_digest_of(bytes, &self.digest),
            "OCI content digest mismatch"
        );
        let mut temp = self.temporary()?;
        temp.write_all(bytes)?;
        self.publish(temp).await?;
        Ok(())
    }
    /// Publishes a download the caller verified against this digest, marks it, and returns it.
    pub(crate) async fn publish(&self, temp: tempfile::NamedTempFile) -> anyhow::Result<File> {
        let (cache, source, digest) =
            (self.cache.clone(), self.source.clone(), self.digest.clone());
        // Syncing and waiting for the marker lock block, so they run off the async workers.
        tokio::task::spawn_blocking(move || persist(&cache.0, &source, &digest, temp))
            .await
            .context("OCI cache publish worker failed")?
    }
    fn evict(&self) -> anyhow::Result<()> {
        tracing::warn!(digest = %self.digest, "removed a cached OCI blob that failed verification");
        match self.cache.0.blobs.remove(self.name()) {
            Err(error) if !is_missing(&error) => Err(error),
            _ => Ok(()),
        }
    }
}

// Publishes before marking, both before the caller drops its slot, so a waiter sees both.
fn persist(
    shared: &Shared,
    source: &Source,
    digest: &str,
    temp: tempfile::NamedTempFile,
) -> anyhow::Result<File> {
    let name = &digest["sha256:".len()..];
    match shared.blobs.file(name) {
        // The verified download replaces whatever copy is there; readers keep the old inode.
        Ok(_) => shared.blobs.replace(name, temp)?,
        Err(error) if is_missing(&error) => {
            if let Err(error) = shared.blobs.publish(name, temp) {
                // A pull from another source may have published the same digest first.
                anyhow::ensure!(shared.blobs.file(name).is_ok(), error);
            }
        }
        Err(error) => return Err(error),
    }
    marks::mark(shared, source, digest)?;
    let file = shared.blobs.file(name)?;
    touch(&file);
    Ok(file)
}

/// A blob's mtime is its last use, which drives LRU pruning. Best effort.
fn touch(file: &File) {
    let _ = file.set_modified(std::time::SystemTime::now());
}

fn is_digest_of(bytes: &[u8], digest: &str) -> bool {
    format!("sha256:{:x}", Sha256::digest(bytes)) == digest
}

pub(super) fn hash_file(file: &mut File) -> anyhow::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

pub(super) fn is_missing(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    })
}
