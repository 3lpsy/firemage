use crate::*;
use firemage_mount_sync::{Endpoint, OperationContext};
use firemage_mount_types::RelativePath;
use std::io::{self, Read, Write};
impl<T: Read + Write + Send> Endpoint for RemoteEndpoint<T> {
    fn is_ordered_ignore_required(&self) -> bool {
        self.ordered_ignores
    }
    fn apply_batch(
        &mut self,
        entries: &[firemage_mount_sync::BatchEntry],
        input: &mut dyn firemage_mount_sync::BatchInput,
    ) -> io::Result<firemage_mount_sync::BatchOutcome> {
        self.apply_entries(entries, input)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        &self.issues
    }
    fn is_reconnect_required(&self) -> bool {
        RemoteEndpoint::is_reconnect_required(self)
    }
    fn is_poisoned(&self) -> bool {
        self.stream.failed
    }
    fn session_epoch(&self) -> u64 {
        self.epoch
    }
    fn tree_identity(&self) -> Option<&str> {
        self.identity.as_deref()
    }
    fn set_operation_context(&mut self, context: Option<OperationContext>) {
        self.context = context;
    }
    fn begin_sync(&mut self, operation: SyncOperation) -> io::Result<SyncTicket> {
        operation.ensure_valid().map_err(io::Error::other)?;
        self.request(Request::BeginSync {
            operation: operation.clone(),
        })?;
        match self.response()? {
            Response::SyncTicket { ticket } if ticket.operation == operation => {
                if let Err(error) = ticket.ensure_valid() {
                    return self.poison(io::Error::other(error));
                }
                Ok(ticket)
            }
            _ => self.poison(io::Error::other("unexpected mount sync ticket")),
        }
    }
    fn report_committed(&mut self, ticket: &SyncTicket, revision: u64) -> io::Result<()> {
        ticket.ensure_valid().map_err(io::Error::other)?;
        self.request(Request::ReportCommitted {
            ticket: ticket.clone(),
            revision,
        })?;
        self.done()
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        self.request(Request::IsDirty)?;
        match self.response()? {
            Response::Dirty { changed } => Ok(changed),
            _ => self.poison(io::Error::other("invalid mount change notification")),
        }
    }
    fn scan(&mut self) -> io::Result<firemage_mount_types::Manifest> {
        self.scan_manifest(false, &mut |_| Ok(()))
    }
    fn scan_cached(&mut self) -> io::Result<firemage_mount_types::Manifest> {
        self.scan_manifest(true, &mut |_| Ok(()))
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<firemage_mount_types::Manifest> {
        self.scan_manifest(cached, report)
    }
    fn retained_directories(&self) -> &[RelativePath] {
        &self.retained
    }
    fn skipped(&self) -> &[RelativePath] {
        &self.skipped
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        &self.deferred
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &firemage_mount_types::Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        self.read_entry(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&firemage_mount_types::Entry>,
        desired: &firemage_mount_types::Entry,
        input: &mut dyn Read,
    ) -> io::Result<firemage_mount_types::Entry> {
        self.apply_entry(path, expected, desired, input)
    }
    fn remove(
        &mut self,
        path: &RelativePath,
        expected: &firemage_mount_types::Entry,
    ) -> io::Result<()> {
        self.request(Request::Remove {
            path: path.clone(),
            expected: expected.clone(),
        })?;
        self.done()
    }
}
