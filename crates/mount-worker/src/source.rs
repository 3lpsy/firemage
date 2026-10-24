use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Entry, Manifest, RelativePath};
use std::io::{self, Read, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct TrackedSource<E> {
    pub endpoint: E,
    pub failed: Arc<AtomicBool>,
}
impl<E: Endpoint> TrackedSource<E> {
    fn observed<T>(&self, operation: &str, result: io::Result<T>) -> io::Result<T> {
        result.map_err(|error| {
            if firemage_mount_sync::work_interruption_kind(&error).is_some() {
                return firemage_mount_sync::endpoint_context(
                    error,
                    format!("mount source {operation}"),
                );
            }
            if firemage_mount_sync::endpoint_error_kind(&error).is_none()
                && firemage_mount_sync::work_interruption_kind(&error).is_none()
            {
                self.failed.store(true, Ordering::Release);
            }
            let error =
                firemage_mount_sync::endpoint_context(error, format!("mount source {operation}"));
            if matches!(
                error.kind(),
                io::ErrorKind::NotConnected
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::BrokenPipe
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::TimedOut
            ) {
                unavailable(error)
            } else {
                error
            }
        })
    }
}

#[derive(Debug)]
struct Unavailable(io::Error);
impl std::fmt::Display for Unavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}
impl std::error::Error for Unavailable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}
pub(crate) fn unavailable(error: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, Unavailable(error))
}
pub(crate) fn is_unavailable(error: &io::Error) -> bool {
    let mut current: &(dyn std::error::Error + 'static) = error;
    loop {
        if current.is::<Unavailable>() {
            return true;
        }
        current = if let Some(error) = current.downcast_ref::<io::Error>() {
            let Some(cause) = error.get_ref() else {
                return false;
            };
            cause
        } else {
            let Some(cause) = current.source() else {
                return false;
            };
            cause
        };
    }
}
impl<E: Endpoint> Endpoint for TrackedSource<E> {
    fn is_ordered_ignore_required(&self) -> bool {
        self.endpoint.is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[firemage_mount_sync::BatchEntry],
        input: &mut dyn firemage_mount_sync::BatchInput,
    ) -> io::Result<firemage_mount_sync::BatchOutcome> {
        let result = self.endpoint.apply_batch(entries, input);
        self.observed("batch apply", result)
    }
    fn is_local(&self) -> bool {
        self.endpoint.is_local()
    }
    fn is_reconnect_required(&self) -> bool {
        self.endpoint.is_reconnect_required()
    }
    fn is_poisoned(&self) -> bool {
        self.endpoint.is_poisoned()
    }
    fn scan_with_activity(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(
            firemage_mount_sync::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let result = self.endpoint.scan_with_activity(cached, report);
        self.observed("scan", result)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        self.endpoint.scan_issues()
    }
    fn set_operation_context(&mut self, context: Option<firemage_mount_sync::OperationContext>) {
        self.endpoint.set_operation_context(context)
    }
    fn scan_with_work(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        let result = self.endpoint.scan_with_work(cached, report);
        self.observed("scan", result)
    }
    fn session_epoch(&self) -> u64 {
        self.endpoint.session_epoch()
    }
    fn tree_identity(&self) -> Option<&str> {
        self.endpoint.tree_identity()
    }
    fn scan_cached(&mut self) -> io::Result<Manifest> {
        let result = self.endpoint.scan_cached();
        self.observed("cached scan", result)
    }
    fn is_dirty(&mut self) -> io::Result<bool> {
        let result = self.endpoint.is_dirty();
        self.observed("change check", result)
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        let result = self.endpoint.scan();
        self.observed("scan", result)
    }
    fn retained_directories(&self) -> &[RelativePath] {
        self.endpoint.retained_directories()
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
        let result = self.endpoint.read(path, expected, output);
        self.observed("read", result)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        let result = self.endpoint.apply(path, expected, desired, input);
        self.observed("apply", result)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        let result = self.endpoint.remove(path, expected);
        self.observed("remove", result)
    }
}

pub(crate) struct PeriodicSource<'a> {
    pub endpoint: &'a mut dyn Endpoint,
}
impl Endpoint for PeriodicSource<'_> {
    fn is_ordered_ignore_required(&self) -> bool {
        self.endpoint.is_ordered_ignore_required()
    }
    fn apply_batch(
        &mut self,
        entries: &[firemage_mount_sync::BatchEntry],
        input: &mut dyn firemage_mount_sync::BatchInput,
    ) -> io::Result<firemage_mount_sync::BatchOutcome> {
        self.endpoint.apply_batch(entries, input)
    }
    fn is_local(&self) -> bool {
        self.endpoint.is_local()
    }
    fn scan_with_activity(
        &mut self,
        _cached: bool,
        report: &mut dyn FnMut(
            firemage_mount_sync::ObservedWork,
            firemage_mount_types::SyncActivity,
        ) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.endpoint.scan_with_activity(true, report)
    }
    fn scan_issues(&self) -> &[firemage_mount_types::ScanIssue] {
        self.endpoint.scan_issues()
    }
    fn set_operation_context(&mut self, context: Option<firemage_mount_sync::OperationContext>) {
        self.endpoint.set_operation_context(context)
    }
    fn scan_with_work(
        &mut self,
        _cached: bool,
        report: &mut dyn FnMut(firemage_mount_sync::ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.endpoint.scan_with_work(true, report)
    }
    fn session_epoch(&self) -> u64 {
        self.endpoint.session_epoch()
    }
    fn tree_identity(&self) -> Option<&str> {
        self.endpoint.tree_identity()
    }
    fn scan(&mut self) -> io::Result<Manifest> {
        self.endpoint.scan_cached()
    }
    fn retained_directories(&self) -> &[RelativePath] {
        self.endpoint.retained_directories()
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
        self.endpoint.read(path, expected, output)
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        self.endpoint.apply(path, expected, desired, input)
    }
    fn remove(&mut self, path: &RelativePath, expected: &Entry) -> io::Result<()> {
        self.endpoint.remove(path, expected)
    }
}

#[cfg(test)]
#[path = "tests/source_tests.rs"]
mod tests;
