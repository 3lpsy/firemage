use crate::{FilesystemEndpoint, scan_state::ScanState, sys};
use firemage_mount_types::{RelativePath, ScanIssueCode};
use std::{
    io,
    os::fd::{AsRawFd, OwnedFd},
};

impl FilesystemEndpoint {
    pub(crate) fn collect(
        &mut self,
        prefix: &[u8],
        scan: &mut ScanState,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut dir = self.open_scan_directory(prefix)?;
        let directory = sys::stat(dir.as_raw_fd())?;
        if let Some(watcher) = &mut self.watcher {
            watcher.directory(prefix, &dir);
        }
        let bound = self
            .limits
            .max_entries
            .saturating_mul(4)
            .saturating_add(1024);
        let operation = self.operation.clone();
        let mut checkpoint = || {
            operation
                .as_ref()
                .map_or(Ok(()), |context| context.checkpoint())
        };
        let mut names = sys::list_bounded(dir.as_raw_fd(), bound, &mut checkpoint)?;
        let mut reclaimed = false;
        for name in &names {
            checkpoint()?;
            reclaimed |= crate::staging::reclaim_with_checkpoint(
                self.root.as_raw_fd(),
                dir.as_raw_fd(),
                name,
                self.limits.max_entries,
                &mut checkpoint,
            )?;
        }
        if reclaimed {
            names = sys::list_bounded(dir.as_raw_fd(), bound, &mut checkpoint)?;
        }
        for name in &names {
            checkpoint()?;
            let Some(path) = self.scan_path(prefix, name, scan)? else {
                continue;
            };
            if self.filters.is_excluded(&path) && !self.filters.is_traversable(&path) {
                if !prefix.is_empty() {
                    scan.retained
                        .insert(RelativePath::new(prefix).map_err(io::Error::other)?);
                }
                continue;
            }
            if scan.paths.len() + scan.skipped.len() >= bound {
                return Err(io::Error::other("mount entry count limit exceeded"));
            }
            let stat = match sys::stat_at(dir.as_raw_fd(), name) {
                Ok(stat) => stat,
                Err(error) => {
                    scan.defer(&path, error)?;
                    continue;
                }
            };
            if self.filters.is_excluded(&path) && stat.st_mode & libc::S_IFMT != libc::S_IFDIR {
                if !prefix.is_empty() {
                    scan.retained
                        .insert(RelativePath::new(prefix).map_err(io::Error::other)?);
                }
                continue;
            }
            scan.work.entries = scan
                .work
                .entries
                .checked_add(1)
                .ok_or_else(|| io::Error::other("mount work count overflow"))?;
            if let Some(operation) = &self.operation {
                operation.record_scan(1, 0);
            }
            if stat.st_mode & libc::S_IFMT == libc::S_IFREG
                && self.filters.is_selected(&path)
                && stat.st_size >= 0
                && stat.st_size as u64 <= self.limits.max_file_bytes
            {
                scan.work.bytes = scan
                    .work
                    .bytes
                    .checked_add(u64::try_from(stat.st_size).map_err(io::Error::other)?)
                    .ok_or_else(|| io::Error::other("mount work size overflow"))?;
            }
            if scan.work.entries.is_multiple_of(256) {
                report(scan.work)?;
            }
            if stat.st_mode & libc::S_IFMT == libc::S_IFDIR && !self.filters.is_traversable(&path) {
                scan.skipped.insert(path);
                if !prefix.is_empty() {
                    scan.retained
                        .insert(RelativePath::new(prefix).map_err(io::Error::other)?);
                }
                continue;
            }
            match stat.st_mode & libc::S_IFMT {
                libc::S_IFREG => (),
                libc::S_IFDIR => {
                    // Release ancestors during recursion, then verify the confined reopen's identity.
                    drop(dir);
                    let collected = self.collect(path.as_bytes(), scan, report);
                    dir = self.open_scan_directory(prefix)?;
                    let reopened = sys::stat(dir.as_raw_fd())?;
                    if (directory.st_dev, directory.st_ino) != (reopened.st_dev, reopened.st_ino) {
                        return Err(firemage_mount_sync::changed(
                            "directory replaced during scan",
                        ));
                    }
                    if let Err(error) = collected {
                        scan.defer(&path, error)?;
                    }
                }
                libc::S_IFLNK => {
                    let target = match sys::read_link(dir.as_raw_fd(), name) {
                        Ok(target) => target,
                        Err(error) => {
                            scan.defer(&path, error)?;
                            continue;
                        }
                    };
                    if let Err(error) = self.normalize_link(&path, &target) {
                        scan.protect(path, ScanIssueCode::UnsafeLink, error);
                        continue;
                    }
                }
                _ => {
                    scan.protect(
                        path,
                        ScanIssueCode::UnsupportedType,
                        "Skipped: sockets, FIFOs and device files cannot be synchronized.",
                    );
                    continue;
                }
            }
            scan.paths.insert(path, stat);
        }
        // A changed name protects only that subtree; stable siblings can still converge.
        let after = sys::list_bounded(dir.as_raw_fd(), bound, &mut checkpoint)?;
        for name in sorted_difference(&names, &after) {
            if let Some(path) = self.scan_path(prefix, name, scan)?
                && (!self.filters.is_excluded(&path) || self.filters.is_traversable(&path))
            {
                scan.protect(
                    path,
                    ScanIssueCode::Changed,
                    "Directory entry changed during scan; retrying.",
                );
            }
        }
        Ok(())
    }

    fn open_scan_directory(&self, prefix: &[u8]) -> io::Result<OwnedFd> {
        if prefix.is_empty() {
            sys::duplicate(self.root.as_raw_fd())
        } else {
            sys::open_beneath(
                self.root.as_raw_fd(),
                prefix,
                libc::O_RDONLY | libc::O_DIRECTORY,
            )
        }
    }

    fn scan_path(
        &self,
        prefix: &[u8],
        name: &[u8],
        scan: &mut ScanState,
    ) -> io::Result<Option<RelativePath>> {
        let mut bytes = prefix.to_vec();
        if !bytes.is_empty() {
            bytes.push(b'/');
        }
        bytes.extend_from_slice(name);
        match RelativePath::new(bytes) {
            Ok(path) => Ok(Some(path)),
            Err(error) if !prefix.is_empty() => {
                scan.protect(
                    RelativePath::new(prefix).map_err(io::Error::other)?,
                    ScanIssueCode::PathLimit,
                    error,
                );
                Ok(None)
            }
            Err(error) => Err(io::Error::other(error)),
        }
    }
}

// Directory listings are sorted; repeated observations of a name have set semantics here.
fn sorted_difference<'a>(
    before: &'a [Vec<u8>],
    after: &'a [Vec<u8>],
) -> impl Iterator<Item = &'a [u8]> {
    let mut before = before.iter().peekable();
    let mut after = after.iter().peekable();
    std::iter::from_fn(move || {
        loop {
            let (name, common) = match (before.peek(), after.peek()) {
                (None, None) => return None,
                (Some(name), None) | (None, Some(name)) => (*name, false),
                (Some(left), Some(right)) => (*left.min(right), left == right),
            };
            while before.peek().is_some_and(|next| *next == name) {
                before.next();
            }
            while after.peek().is_some_and(|next| *next == name) {
                after.next();
            }
            if !common {
                return Some(name.as_slice());
            }
        }
    })
}

#[cfg(test)]
#[path = "tests/scan_collect_tests.rs"]
mod tests;
