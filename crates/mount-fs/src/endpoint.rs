#![allow(unsafe_code)]
use crate::sys;
use firemage_mount_sync::{Endpoint, changed};
use firemage_mount_types::{Entry, EntryKind, Limits, Manifest, Permissions, RelativePath};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;

pub struct FilesystemEndpoint {
    pub(crate) root: OwnedFd,
    pub(crate) watcher: Option<crate::watch::Watcher>,
    pub(crate) hashes: std::cell::RefCell<crate::hash_cache::HashCache>,
    pub(crate) filters: firemage_mount_sync::FilterRules,
    pub(crate) limits: Limits,
    pub(crate) permissions: Permissions,
    pub(crate) hardlinks: BTreeMap<(u64, u64), u64>,
    pub(crate) leaders: BTreeMap<(u64, u64), RelativePath>,
    pub(crate) members: BTreeMap<(u64, u64), std::collections::BTreeSet<RelativePath>>,
    pub(crate) fresh: BTreeMap<RelativePath, (u64, u64, u64)>,
    pub(crate) skipped: Vec<RelativePath>,
    pub(crate) deferred: Vec<RelativePath>,
    pub(crate) issues: Vec<firemage_mount_types::ScanIssue>,
    pub(crate) retained: Vec<RelativePath>,
    pub(crate) identity: Option<String>,
    pub(crate) operation: Option<firemage_mount_sync::OperationContext>,
    pub(crate) link_root: Option<firemage_mount_types::LinkRoot>,
}

impl FilesystemEndpoint {
    pub fn open(root: &Path, limits: Limits, permissions: Permissions) -> io::Result<Self> {
        let (directory, canonical) = crate::link_root::open(root)?;
        Self::from_directory(directory, limits, permissions)?.with_link_root(&canonical)
    }

    /// The parent authorizes and pins this directory before passing its descriptor.
    pub fn from_directory(
        root: OwnedFd,
        limits: Limits,
        permissions: Permissions,
    ) -> io::Result<Self> {
        limits.ensure_valid().map_err(io::Error::other)?;
        permissions.ensure_valid().map_err(io::Error::other)?;
        if sys::stat(root.as_raw_fd())?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(io::Error::other("mount root is not a directory"));
        }
        let watcher = Some(crate::watch::Watcher::new(&root));
        Ok(Self {
            root,
            watcher,
            hashes: Default::default(),
            filters: Default::default(),
            limits,
            permissions,
            hardlinks: BTreeMap::new(),
            leaders: BTreeMap::new(),
            members: BTreeMap::new(),
            fresh: BTreeMap::new(),
            skipped: Vec::new(),
            deferred: Vec::new(),
            issues: Vec::new(),
            retained: Vec::new(),
            identity: None,
            operation: None,
            link_root: None,
        })
    }

    pub fn with_ignores(self, patterns: &[String]) -> io::Result<Self> {
        self.with_filters(&firemage_mount_types::default_include_patterns(), patterns)
    }
    pub fn with_filters(mut self, include: &[String], ignore: &[String]) -> io::Result<Self> {
        self.filters = firemage_mount_sync::FilterRules::new(include, ignore)?;
        self.hashes.get_mut().clear();
        if let Some(watcher) = &mut self.watcher {
            watcher.invalidate();
        }
        Ok(self)
    }
    pub fn identity(&self) -> io::Result<(u64, u64)> {
        let stat = sys::stat(self.root.as_raw_fd())?;
        Ok((stat.st_dev, stat.st_ino))
    }
    /// Reports `identity` as this tree's identity in the mount handshake.
    pub fn with_tree_identity(mut self, identity: String) -> Self {
        self.identity = Some(identity);
        self
    }

    pub(crate) fn ensure_links(&self, stat: &libc::stat) -> io::Result<()> {
        Self::ensure_link_proof(stat, &self.hardlinks)
    }

    pub(crate) fn ensure_link_proof(
        stat: &libc::stat,
        proof: &BTreeMap<(u64, u64), u64>,
    ) -> io::Result<()> {
        if stat.st_nlink != 1 && proof.get(&(stat.st_dev, stat.st_ino)) != Some(&stat.st_nlink) {
            return Err(changed(
                "file link count differs from the complete scan proof",
            ));
        }
        Ok(())
    }

    pub(crate) fn removed_inode(&mut self, stat: &libc::stat, path: &RelativePath) {
        if let Some(count) = self.hardlinks.get_mut(&(stat.st_dev, stat.st_ino)) {
            *count = count.saturating_sub(1);
            let key = (stat.st_dev, stat.st_ino);
            if let Some(members) = self.members.get_mut(&key) {
                members.remove(path);
                if let Some(leader) = members.first() {
                    self.leaders.insert(key, leader.clone());
                }
            }
        }
    }

    pub(crate) fn ensure_expected(
        &self,
        path: &RelativePath,
        expected: Option<&Entry>,
    ) -> io::Result<()> {
        match (self.entry(path), expected) {
            (Ok(actual), Some(expected))
                if &actual == expected
                    || (matches!(actual.kind, EntryKind::Directory)
                        && actual.is_content_equal(expected)) =>
            {
                Ok(())
            }
            (Err(error), None) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            (Err(error), _) => Err(crate::races::observed(error)),
            _ => Err(changed("mount entry changed before mutation")),
        }
    }
}

impl Endpoint for FilesystemEndpoint {
    fn is_ordered_ignore_required(&self) -> bool {
        self.filters.is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[firemage_mount_sync::BatchEntry],
        input: &mut dyn firemage_mount_sync::BatchInput,
    ) -> io::Result<firemage_mount_sync::BatchOutcome> {
        self.apply_entries(entries, input)
            .map_err(crate::races::observed)
    }
    fn is_local(&self) -> bool {
        true
    }
    fn set_operation_context(&mut self, context: Option<firemage_mount_sync::OperationContext>) {
        self.operation = context;
    }
    fn scan_with_work(
        &mut self,
        _cached: bool,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.complete_scan_with_work(report)
    }
    fn scan_with_activity(
        &mut self,
        _cached: bool,
        report: &mut dyn FnMut(
            firemage_mount_sync::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.complete_scan_with_activity(true, report)
    }
    fn tree_identity(&self) -> Option<&str> {
        self.identity.as_deref()
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        self.watcher
            .as_mut()
            .map_or(Ok(true), |watcher| watcher.is_dirty())
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.complete_scan()
    }
    /// Special files and symlinks resolving outside the root, sorted.
    fn retained_directories(&self) -> &[RelativePath] {
        &self.retained
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.skipped
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        &self.deferred
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        &self.issues
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.read_entry(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.filters.ensure_visible(path, desired)?;
        if let Some(expected) = expected {
            self.filters.ensure_visible(path, expected)?;
        }
        self.apply_entry(path, expected, desired, input)
            .map_err(crate::races::observed)?;
        #[cfg(feature = "benchmark-faults")]
        firemage_mount_sync::benchmark::checkpoint("mutation-before-ack", Some(path.as_bytes()));
        Ok(self.committed_entry(desired))
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.filters.ensure_visible(path, expected)?;
        self.ensure_expected(path, Some(expected))?;
        let (parent, name) = sys::parent(&self.root, path.as_bytes())?;
        let name = sys::cstring(&name)?;
        let flags = if matches!(expected.kind, EntryKind::Directory) {
            libc::AT_REMOVEDIR
        } else {
            0
        };
        let previous = sys::stat_at(parent.as_raw_fd(), name.as_bytes())?;
        sys::cvt(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) })
            .map_err(crate::races::removed)?;
        self.removed_inode(&previous, path);
        sys::sync(parent.as_raw_fd())
    }
}

impl FilesystemEndpoint {
    pub(crate) fn committed_entry(&self, desired: &Entry) -> Entry {
        let mut committed = desired.clone();
        committed.mode = match desired.kind {
            EntryKind::Directory => self.permissions.directory_mode,
            EntryKind::File { .. } => self.permissions.file_mode | (desired.mode & 0o111),
            EntryKind::Symlink { .. } => 0o777,
        };
        committed
            .xattrs
            .retain(|name, _| self.permissions.xattrs.contains(name));
        committed
    }
}
