use crate::S3Storage;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, Manifest, RelativePath};
use std::io::{self, Read, Write};

/// Use on the trusted broker's dedicated thread, never inside an async runtime.
pub struct S3Endpoint {
    storage: S3Storage,
    retained: Vec<RelativePath>,
    runtime: tokio::runtime::Runtime,
}
impl S3Endpoint {
    pub fn new(storage: S3Storage) -> io::Result<Self> {
        // Database connection returns and HTTP cleanup must run while the broker waits for input.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("mount-storage-async")
            .enable_all()
            .build()?;
        Ok(Self {
            storage,
            runtime,
            retained: Vec::new(),
        })
    }
    pub fn storage(&self) -> &S3Storage {
        &self.storage
    }
}
pub(super) fn error(error: anyhow::Error) -> io::Error {
    // Preserve typed filesystem-style outcomes through the async storage boundary.
    match error.downcast::<io::Error>() {
        Ok(error) => error,
        Err(error) => io::Error::other(error),
    }
}
impl Endpoint for S3Endpoint {
    fn is_ordered_ignore_required(&self) -> bool {
        self.storage.filters.is_ordered_ignore_required()
    }
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        let manifest = self
            .runtime
            .block_on(self.storage.run_authorized(self.storage.poll_scan()))
            .map_err(error)?;
        self.retained = self
            .storage
            .cache
            .lock()
            .map_err(|_| io::Error::other("object cache lock failed"))?
            .retained
            .clone();
        Ok(manifest)
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        let manifest = self
            .runtime
            .block_on(self.storage.run_authorized(self.storage.scan()))
            .map_err(error)?;
        self.retained = self
            .storage
            .cache
            .lock()
            .map_err(|_| io::Error::other("object cache lock failed"))?
            .retained
            .clone();
        Ok(manifest)
    }
    fn retained_directories(&self) -> &[RelativePath] {
        &self.retained
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.runtime
            .block_on(
                self.storage
                    .run_authorized(self.storage.read(path, expected, output)),
            )
            .map_err(error)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.runtime
            .block_on(
                self.storage
                    .run_authorized(self.storage.apply(path, expected, desired, input)),
            )
            .map_err(error)?;
        Ok(desired.clone())
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.runtime
            .block_on(
                self.storage
                    .run_authorized(self.storage.remove(path, expected)),
            )
            .map_err(error)
    }
}
