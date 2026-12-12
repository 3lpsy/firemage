use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::changed;
use firemage_mount_types::RelativePath;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read},
    ops::Bound,
    os::fd::AsRawFd,
};

#[derive(Default)]
pub(crate) struct HashCache(BTreeMap<RelativePath, (libc::stat, [u8; 32])>);

impl HashCache {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn remove(&mut self, path: &RelativePath) {
        self.0.remove(path);
    }
    pub fn retain(&mut self, paths: &firemage_mount_types::Manifest) {
        self.0.retain(|path, _| paths.contains_key(path));
    }
    /// Drops the digests of `paths` and everything beneath them, then of every other link to a
    /// dropped multiply linked file: a write through one link raises an event for that one only.
    pub fn invalidate(&mut self, paths: &BTreeSet<Vec<u8>>) {
        let mut dropped = Vec::new();
        for path in paths {
            dropped.extend(self.0.remove(path.as_slice()));
            let mut prefix = path.clone();
            prefix.push(b'/');
            let beneath: Vec<_> = self
                .0
                .range::<[u8], _>((Bound::Included(prefix.as_slice()), Bound::Unbounded))
                .take_while(|(key, _)| key.as_bytes().starts_with(&prefix))
                .map(|(key, _)| key.clone())
                .collect();
            dropped.extend(beneath.iter().filter_map(|key| self.0.remove(key)));
        }
        let linked: BTreeSet<_> = dropped
            .iter()
            .filter(|(stat, _)| stat.st_nlink > 1)
            .map(|(stat, _)| (stat.st_dev, stat.st_ino))
            .collect();
        if !linked.is_empty() {
            self.0
                .retain(|_, (stat, _)| !linked.contains(&(stat.st_dev, stat.st_ino)));
        }
    }
}

impl FilesystemEndpoint {
    /// Re-hashes every file this often; between audits only the paths inotify names are.
    pub fn with_audit_interval(mut self, audit: std::time::Duration) -> Self {
        if let Some(watcher) = &mut self.watcher {
            watcher.set_audit(audit);
        }
        self
    }
    /// Scans invalidate on watcher changes and audits before comparing opened inode metadata.
    pub(crate) fn file_digest(
        &self,
        path: &RelativePath,
        file: &mut File,
        before: &libc::stat,
        report: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<[u8; 32]> {
        if let Some(operation) = &self.operation {
            operation.checkpoint()?;
        }
        if let Some((stamp, digest)) = self.hashes.borrow().0.get(path)
            && before.st_ctime_nsec != 0
            && before.st_mtime_nsec != 0
            && sys::is_same(stamp, before)
        {
            return Ok(*digest);
        }
        let mut hasher = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0u8; 65536];
        loop {
            if let Some(operation) = &self.operation {
                operation.checkpoint()?;
            }
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            bytes = bytes
                .checked_add(count as u64)
                .ok_or_else(|| io::Error::other("mount hash size overflow"))?;
            if bytes > self.limits.max_file_bytes {
                return Err(changed("file grew while hashing"));
            }
            hasher.update(&buffer[..count]);
            if let Some(operation) = &self.operation {
                operation.record_scan(0, count as u64);
            }
            report()?;
        }
        if bytes != before.st_size as u64 || !sys::is_same(before, &sys::stat(file.as_raw_fd())?) {
            return Err(changed("file changed while hashing"));
        }
        let digest = hasher.finalize().into();
        let mut cache = self.hashes.borrow_mut();
        if cache.0.len() >= self.limits.max_entries && !cache.0.contains_key(path) {
            cache.clear();
        }
        cache.0.insert(path.clone(), (*before, digest));
        Ok(digest)
    }
}

#[cfg(test)]
mod tests;
