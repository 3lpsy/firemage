use std::{fs::File, sync::Arc};

/// The data directory's locked `server.lock`, shared by the engine and every local authority
/// derived from it. The last holder unlocks before closing: a child another thread forked keeps
/// a copy of the descriptor until it execs, and a plain close would leave the flock held.
pub struct DataDirectoryLock(File);

impl DataDirectoryLock {
    pub fn new(file: File) -> Arc<Self> {
        Arc::new(Self(file))
    }
    pub fn file(&self) -> &File {
        &self.0
    }
}

impl Drop for DataDirectoryLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
