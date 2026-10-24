use crate::Endpoint;
use firemage_mount_types::{Entry, Manifest, RelativePath};
use std::io::{self, Read, Write};

pub struct FilteredEndpoint<E> {
    inner: E,
    rules: crate::FilterRules,
    retained: Vec<RelativePath>,
}
impl<E: Endpoint> FilteredEndpoint<E> {
    pub fn new(inner: E, patterns: &[String]) -> io::Result<Self> {
        Self::with_filters(
            inner,
            &firemage_mount_types::default_include_patterns(),
            patterns,
        )
    }
    pub fn with_filters(inner: E, include: &[String], ignore: &[String]) -> io::Result<Self> {
        Ok(Self {
            inner,
            rules: crate::FilterRules::new(include, ignore)?,
            retained: Vec::new(),
        })
    }
    pub fn inner_mut(&mut self) -> &mut E {
        &mut self.inner
    }
    fn filter(&mut self, mut manifest: Manifest) -> io::Result<Manifest> {
        self.retained = self.inner.retained_directories().to_vec();
        self.rules
            .filter_manifest(&mut manifest, &mut self.retained)?;
        Ok(manifest)
    }
}
impl<E: Endpoint> Endpoint for FilteredEndpoint<E> {
    fn is_ordered_ignore_required(&self) -> bool {
        self.rules.is_ordered_ignore_required() || self.inner.is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[crate::BatchEntry],
        input: &mut dyn crate::BatchInput,
    ) -> io::Result<crate::BatchOutcome> {
        crate::ensure_batch(entries, crate::MAX_BATCH_BYTES)?;
        for entry in entries {
            self.rules.ensure_visible(&entry.path, &entry.desired)?;
        }
        self.inner.apply_batch(entries, input)
    }
    fn is_local(&self) -> bool {
        self.inner.is_local()
    }
    fn is_reconnect_required(&self) -> bool {
        self.inner.is_reconnect_required()
    }
    fn is_poisoned(&self) -> bool {
        self.inner.is_poisoned()
    }
    fn scan_with_activity(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(
            crate::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let manifest = self.inner.scan_with_activity(cached, report)?;
        self.filter(manifest)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        self.inner.scan_issues()
    }
    fn begin_sync(
        &mut self,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<firemage_mount_types::SyncTicket> {
        self.inner.begin_sync(operation)
    }
    fn report_committed(
        &mut self,
        ticket: &firemage_mount_types::SyncTicket,
        revision: u64,
    ) -> io::Result<()> {
        self.inner.report_committed(ticket, revision)
    }
    fn set_operation_context(&mut self, context: Option<crate::OperationContext>) {
        self.inner.set_operation_context(context)
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(crate::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let manifest = self.inner.scan_with_work(cached, report)?;
        self.filter(manifest)
    }
    fn session_epoch(&self) -> u64 {
        self.inner.session_epoch()
    }
    fn tree_identity(&self) -> Option<&str> {
        self.inner.tree_identity()
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        self.inner.is_dirty()
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        let manifest = self.inner.scan()?;
        self.filter(manifest)
    }
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        let manifest = self.inner.scan_cached()?;
        self.filter(manifest)
    }
    fn retained_directories(&self) -> &[RelativePath] {
        &self.retained
    }
    fn skipped(&self) -> &[RelativePath] {
        self.inner.skipped()
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        self.inner.deferred_paths()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        self.rules.ensure_selected(path)?;
        self.inner.read(path, expected, out)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.rules.ensure_visible(path, desired)?;
        if let Some(expected) = expected {
            self.rules.ensure_visible(path, expected)?;
        }
        self.inner.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.rules.ensure_visible(path, expected)?;
        self.inner.remove(path, expected)
    }
}
