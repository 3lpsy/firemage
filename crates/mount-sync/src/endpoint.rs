use firemage_mount_types::{Entry, Manifest, RelativePath};
use std::io::{self, Read, Write};

/// Each mutation verifies its expected entry before applying replacement bytes.
/// Sources must return errors for incomplete scans and stale observations.
pub trait Endpoint: Send {
    /// A peer must negotiate ordered ignore semantics before accessing this tree.
    fn is_ordered_ignore_required(&self) -> bool {
        false
    }
    /// Local filesystem reads/writes do not consume the mount transport budget.
    fn is_local(&self) -> bool {
        false
    }
    /// A locally interrupted transport lost its framing; only a fresh session can replace it.
    fn is_reconnect_required(&self) -> bool {
        false
    }
    /// A stream that failed for any reason is never reused; a source drops it.
    fn is_poisoned(&self) -> bool {
        self.is_reconnect_required()
    }

    fn begin_sync(
        &mut self,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<firemage_mount_types::SyncTicket> {
        operation.ensure_valid().map_err(io::Error::other)?;
        Ok(firemage_mount_types::SyncTicket {
            operation,
            captured_flush_token: None,
        })
    }
    fn report_committed(
        &mut self,
        ticket: &firemage_mount_types::SyncTicket,
        _revision: u64,
    ) -> io::Result<()> {
        ticket.ensure_valid().map_err(io::Error::other)
    }
    fn set_operation_context(&mut self, _context: Option<crate::OperationContext>) {}
    /// The negotiated stream epoch binds durable intent to its original session.
    fn session_epoch(&self) -> u64 {
        0
    }
    /// A stable id for this endpoint's tree; a change means earlier baselines no longer apply.
    fn tree_identity(&self) -> Option<&str> {
        None
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        Ok(true)
    }
    fn scan(&mut self) -> io::Result<Manifest>;
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        self.scan()
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(crate::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let manifest = if cached {
            self.scan_cached()?
        } else {
            self.scan()?
        };
        let bytes = manifest.values().try_fold(0u64, |sum, entry| {
            sum.checked_add(match entry.kind {
                firemage_mount_types::EntryKind::File { size, .. } => size,
                _ => 0,
            })
            .ok_or_else(|| io::Error::other("mount work size overflow"))
        })?;
        report(crate::ObservedWork {
            entries: manifest.len() as u64,
            bytes,
        })?;
        Ok(manifest)
    }
    fn scan_with_activity(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(
            crate::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.scan_with_work(cached, &mut |work| report(work, Default::default()))
    }
    /// Visible directories whose complete scan found excluded children.
    fn retained_directories(&self) -> &[RelativePath] {
        &[]
    }
    /// Paths the last scan found but left out, such as sockets or links leaving the root.
    /// Wrappers must forward this so the coordinator never reads them as deletions.
    fn skipped(&self) -> &[RelativePath] {
        &[]
    }
    /// Skipped paths whose incomplete observation must preserve earlier comparison facts.
    /// This complete set is independent of display issues and must be covered by `skipped`.
    fn deferred_paths(&self) -> &[RelativePath] {
        &[]
    }
    /// Bounded display issues; `skipped` independently preserves every protected path.
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        &[]
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()>;
    /// Return the entry committed by this operation, including grant-mapped metadata.
    /// Do not acknowledge later external edits through a subsequent scan.
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry>;
    /// Success acknowledges the complete durable batch; failure leaves every missing ACK uncertain.
    fn apply_batch(
        &mut self,
        entries: &[crate::BatchEntry],
        input: &mut dyn crate::BatchInput,
    ) -> io::Result<crate::BatchOutcome> {
        crate::apply_batch_sequential(self, entries, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()>;
}

impl<E: Endpoint + ?Sized> Endpoint for Box<E> {
    fn is_ordered_ignore_required(&self) -> bool {
        self.as_ref().is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[crate::BatchEntry],
        input: &mut dyn crate::BatchInput,
    ) -> io::Result<crate::BatchOutcome> {
        self.as_mut().apply_batch(entries, input)
    }
    fn is_local(&self) -> bool {
        self.as_ref().is_local()
    }
    fn is_reconnect_required(&self) -> bool {
        self.as_ref().is_reconnect_required()
    }
    fn is_poisoned(&self) -> bool {
        self.as_ref().is_poisoned()
    }
    fn scan_with_activity(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(
            crate::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.as_mut().scan_with_activity(cached, report)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        self.as_ref().scan_issues()
    }
    fn begin_sync(
        &mut self,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<firemage_mount_types::SyncTicket> {
        self.as_mut().begin_sync(operation)
    }
    fn report_committed(
        &mut self,
        ticket: &firemage_mount_types::SyncTicket,
        revision: u64,
    ) -> io::Result<()> {
        self.as_mut().report_committed(ticket, revision)
    }
    fn set_operation_context(&mut self, context: Option<crate::OperationContext>) {
        self.as_mut().set_operation_context(context)
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(crate::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.as_mut().scan_with_work(cached, report)
    }
    fn session_epoch(&self) -> u64 {
        self.as_ref().session_epoch()
    }
    fn tree_identity(&self) -> Option<&str> {
        self.as_ref().tree_identity()
    }
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        self.as_mut().scan_cached()
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        self.as_mut().is_dirty()
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.as_mut().scan()
    }
    fn retained_directories(&self) -> &[RelativePath] {
        self.as_ref().retained_directories()
    }
    fn skipped(&self) -> &[RelativePath] {
        self.as_ref().skipped()
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        self.as_ref().deferred_paths()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.as_mut().read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.as_mut().apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.as_mut().remove(path, expected)
    }
}
