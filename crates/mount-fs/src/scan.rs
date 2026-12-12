use crate::{FilesystemEndpoint, scan_state::ScanState, sys};
use firemage_mount_types::{EntryKind, Manifest, ScanIssueCode};
use std::{collections::BTreeMap, io, os::fd::AsRawFd};

impl FilesystemEndpoint {
    pub(crate) fn complete_scan(&mut self) -> io::Result<Manifest> {
        self.complete_scan_with_work(&mut |_| Ok(()))
    }
    pub(crate) fn complete_scan_with_work(
        &mut self,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.complete_scan_with_activity(false, &mut |work, _| report(work))
    }
    pub(crate) fn complete_scan_with_activity(
        &mut self,
        heartbeats: bool,
        report: &mut dyn FnMut(
            firemage_mount_sync::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        match self.watcher.as_mut().map(|watcher| watcher.begin_scan()) {
            None | Some(crate::watch::Invalidation::All) => self.hashes.get_mut().clear(),
            Some(crate::watch::Invalidation::Paths(paths)) => {
                self.hashes.get_mut().invalidate(&paths)
            }
        }
        let operation = self.operation.clone();
        let initial = operation
            .as_ref()
            .map(|context| context.activity())
            .transpose()?
            .unwrap_or_default();
        let mut report = |work| {
            let mut activity = operation
                .as_ref()
                .map(|context| context.activity())
                .transpose()?
                .unwrap_or_default();
            activity.entries_scanned = activity
                .entries_scanned
                .saturating_sub(initial.entries_scanned);
            activity.bytes_hashed = activity.bytes_hashed.saturating_sub(initial.bytes_hashed);
            report(work, activity)
        };
        let mut scan = ScanState::default();
        self.collect(b"", &mut scan, &mut |work| {
            if let Some(operation) = &operation {
                operation.observe("scan", work)?;
            }
            report(work)
        })?;
        report(scan.work)?;
        scan.prune();
        let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut nodes = BTreeMap::new();
        let paths = std::mem::take(&mut scan.paths);
        for (path, observed) in &paths {
            let current = sys::parent(&self.root, path.as_bytes())
                .and_then(|(parent, name)| sys::stat_at(parent.as_raw_fd(), &name));
            let stat = match current {
                Ok(stat) => stat,
                Err(error) => {
                    scan.defer(path, error)?;
                    continue;
                }
            };
            if (stat.st_dev, stat.st_ino, stat.st_mode & libc::S_IFMT)
                != (
                    observed.st_dev,
                    observed.st_ino,
                    observed.st_mode & libc::S_IFMT,
                )
            {
                scan.protect(
                    path.clone(),
                    ScanIssueCode::Changed,
                    "Entry was replaced during scan; retrying.",
                );
                continue;
            }
            if stat.st_mode & libc::S_IFMT == libc::S_IFREG {
                if stat.st_nlink > 1 {
                    groups
                        .entry((stat.st_dev, stat.st_ino))
                        .or_default()
                        .push((path.clone(), stat.st_nlink));
                }
                nodes.insert(path.clone(), (stat.st_dev, stat.st_ino, stat.st_nlink));
            }
        }
        scan.paths = paths;
        scan.prune();
        let mut hardlinks = BTreeMap::new();
        let mut leaders = BTreeMap::new();
        for (key, members) in &groups {
            let selected = members
                .iter()
                .any(|(path, _)| self.filters.is_selected(path));
            let is_complete = members.iter().all(|(path, nlink)| {
                *nlink == members.len() as u64
                    && !scan.is_protected(path)
                    && self.filters.is_selected(path)
            });
            if selected && !is_complete {
                for (path, _) in members {
                    scan.protect(path.clone(), ScanIssueCode::IncompleteHardlink,
                        "Hardlink group extends outside the selected tree; its members are not synchronized.");
                }
                continue;
            }
            if is_complete {
                hardlinks.insert(*key, members.len() as u64);
                if members.len() > 1 {
                    leaders.insert(*key, members[0].0.clone());
                }
            }
        }
        scan.prune();
        let mut entries = Manifest::new();
        let mut last_report = std::time::Instant::now();
        for (path, stat) in std::mem::take(&mut scan.paths) {
            if !self.filters.is_selected(&path) && stat.st_mode & libc::S_IFMT != libc::S_IFDIR {
                let mut bytes = path.as_bytes();
                while let Some(at) = bytes.iter().rposition(|b| *b == b'/') {
                    bytes = &bytes[..at];
                    scan.retained.insert(
                        firemage_mount_types::RelativePath::new(bytes).map_err(io::Error::other)?,
                    );
                }
                continue;
            }
            let mut heartbeat = || {
                if heartbeats && last_report.elapsed() >= std::time::Duration::from_millis(250) {
                    report(scan.work)?;
                    last_report = std::time::Instant::now();
                }
                Ok(())
            };
            heartbeat()?;
            match self.entry_with_progress(&path, &hardlinks, &leaders, &mut heartbeat) {
                Ok(entry) => {
                    if let EntryKind::Symlink { target } = &entry.kind
                        && let Err(error) = self.ensure_link_chain(&path, target)
                    {
                        if crate::links::is_unsafe_link(&error) {
                            scan.protect(path, ScanIssueCode::UnsafeLink, error);
                        } else {
                            scan.defer(&path, error)?;
                        }
                        continue;
                    }
                    entries.insert(path, entry);
                }
                Err(error) => scan.defer(&path, error)?,
            }
        }
        // A failed member makes its whole observed hardlink group unavailable for this pass.
        for members in groups.values() {
            if members.iter().any(|(path, _)| scan.is_protected(path)) {
                for (path, _) in members {
                    if !scan.is_protected(path) {
                        scan.protect(
                            path.clone(),
                            ScanIssueCode::IncompleteHardlink,
                            "Another member of this hardlink group could not be inspected.",
                        );
                    }
                }
            }
        }
        entries.retain(|path, _| !scan.is_protected(path));
        scan.retained.retain(|path| entries.contains_key(path));
        let mut retained: Vec<_> = scan.retained.into_iter().collect();
        self.filters.filter_manifest(&mut entries, &mut retained)?;
        let total = entries.values().try_fold(0u64, |total, entry| {
            total
                .checked_add(match entry.kind {
                    EntryKind::File { size, .. } => size,
                    _ => 0,
                })
                .ok_or_else(|| io::Error::other("mount total size overflow"))
        })?;
        if total > self.limits.max_total_bytes {
            return Err(io::Error::other("mount total size limit exceeded"));
        }
        if entries.len().saturating_add(scan.skipped.len()) > self.limits.max_entries {
            return Err(io::Error::other(
                "mount entry and protected path count limit exceeded",
            ));
        }
        firemage_mount_types::ensure_manifest_links(&entries).map_err(io::Error::other)?;
        self.members.clear();
        for (path, (dev, ino, links)) in &nodes {
            if *links > 1 && entries.contains_key(path) {
                self.members
                    .entry((*dev, *ino))
                    .or_default()
                    .insert(path.clone());
            }
        }
        self.hardlinks = hardlinks;
        self.leaders = leaders;
        self.fresh
            .retain(|path, inode| nodes.get(path) == Some(inode));
        self.skipped = scan.skipped.into_iter().collect();
        self.deferred = scan.deferred.into_iter().collect();
        self.issues = scan.issues;
        self.retained = retained;
        self.hashes.get_mut().retain(&entries);
        report(scan.work)?;
        if let Some(watcher) = &mut self.watcher {
            watcher.finish_scan(scan.is_changed);
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests;
