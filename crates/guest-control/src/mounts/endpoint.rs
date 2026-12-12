use super::registry::Binding;
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, Manifest, RelativePath};
use std::{
    io::{self, Read, Write},
    sync::{Arc, atomic::Ordering},
};

pub(super) struct Fenced {
    pub(super) binding: Arc<Binding>,
    pub(super) epoch: u64,
    pub(super) endpoint: FilesystemEndpoint,
    pub(super) run: Option<Arc<crate::mount_run::RunControl>>,
}
impl Fenced {
    fn ensure_current(&self) -> io::Result<()> {
        if !self.binding.active.load(Ordering::Acquire)
            || self.binding.epoch.load(Ordering::Acquire) != self.epoch
        {
            return Err(io::Error::other("mount session was replaced"));
        }
        Ok(())
    }
}
impl Endpoint for Fenced {
    fn is_ordered_ignore_required(&self) -> bool {
        self.endpoint.is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[firemage_mount_sync::BatchEntry],
        input: &mut dyn firemage_mount_sync::BatchInput,
    ) -> io::Result<firemage_mount_sync::BatchOutcome> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        let result = self.endpoint.apply_batch(entries, input)?;
        self.ensure_current()?;
        Ok(result)
    }
    fn scan_with_activity(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(
            firemage_mount_sync::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.scan_with_activity(cached, report)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        self.endpoint.scan_issues()
    }
    fn retained_directories(&self) -> &[RelativePath] {
        self.endpoint.retained_directories()
    }
    fn session_epoch(&self) -> u64 {
        self.epoch
    }
    fn set_operation_context(&mut self, context: Option<firemage_mount_sync::OperationContext>) {
        self.endpoint.set_operation_context(context);
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.scan_with_work(cached, report)
    }
    fn begin_sync(
        &mut self,
        operation: firemage_mount_types::SyncOperation,
    ) -> io::Result<firemage_mount_types::SyncTicket> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        let captured_flush = self.binding.flush.capture(&operation.run_token);
        self.run
            .as_ref()
            .ok_or_else(|| io::Error::other("compatible managed mount control service required"))?
            .begin(
                &self.binding.definition.attachment.mount_id,
                self.epoch,
                operation,
                captured_flush,
            )
    }
    fn report_committed(
        &mut self,
        ticket: &firemage_mount_types::SyncTicket,
        revision: u64,
    ) -> io::Result<()> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.run
            .as_ref()
            .ok_or_else(|| io::Error::other("compatible managed mount control service required"))?
            .committed(
                &self.binding.definition.attachment.mount_id,
                self.epoch,
                ticket,
                revision,
            )?;
        self.binding.flush.committed(
            &ticket.operation.run_token,
            ticket.captured_flush_token.as_deref(),
        );
        Ok(())
    }
    fn tree_identity(&self) -> Option<&str> {
        self.endpoint.tree_identity()
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        let is_forced = self.binding.flush.is_forcing_sync();
        Ok(self.endpoint.is_dirty()? || is_forced)
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.scan()
    }
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.scan_cached()
    }
    fn skipped(&self) -> &[RelativePath] {
        self.endpoint.skipped()
    }
    fn deferred_paths(&self) -> &[RelativePath] {
        self.endpoint.deferred_paths()
    }
    fn read(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        let _gate = self
            .binding
            .gate
            .lock()
            .map_err(|_| io::Error::other("mount binding lock failed"))?;
        self.ensure_current()?;
        self.endpoint.remove(path, expected)
    }
}
