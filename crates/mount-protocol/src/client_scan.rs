use crate::*;
use firemage_mount_sync::ObservedWork;
use firemage_mount_types::Manifest;
use std::io::{self, Read, Write};
impl<T: Read + Write + Send> RemoteEndpoint<T> {
    pub(crate) fn scan_manifest(
        &mut self,
        cached: bool,
        report: &mut dyn FnMut(ObservedWork) -> io::Result<()>,
    ) -> io::Result<Manifest> {
        self.request(if cached {
            Request::ScanCached
        } else {
            Request::Scan
        })?;
        let mut frames = crate::scan::ScanFrames::new(&self.limits);
        let mut previous = ObservedWork::default();
        let mut work_frames = 0usize;
        let mut issues = Vec::new();
        let mut deferred = std::collections::BTreeSet::new();
        let mut last_activity = firemage_mount_types::SyncActivity::default();
        let mut activity_frames = 0u64;
        loop {
            let result = match self.response()? {
                Response::Activity { activity } => {
                    activity_frames += 1;
                    if activity.entries_scanned < last_activity.entries_scanned
                        || activity.bytes_hashed < last_activity.bytes_hashed
                        || activity.entries_scanned
                            > (self.limits.max_entries as u64).saturating_mul(4)
                        || activity.bytes_hashed > self.limits.max_total_bytes.saturating_mul(4)
                        || activity_frames
                            > 16 + activity.elapsed_ms / 100 + self.limits.max_entries as u64
                    {
                        return self.poison(io::Error::other("invalid mount scan activity"));
                    }
                    if let Some(context) = &self.stream.context {
                        context.record_scan(
                            activity.entries_scanned - last_activity.entries_scanned,
                            activity.bytes_hashed - last_activity.bytes_hashed,
                        );
                    }
                    last_activity = activity;
                    Ok(())
                }
                Response::ScanIssue { issue } => {
                    if issues.len() >= 64 {
                        return self.poison(io::Error::other("too many mount scan issues"));
                    }
                    if let Err(error) = issue.ensure_valid() {
                        return self.poison(io::Error::other(error));
                    }
                    issues.push(issue);
                    Ok(())
                }
                Response::Entry { path, entry } => frames.entry(path, entry),
                Response::Skipped { path } => frames.skipped(path),
                Response::Deferred { path } => {
                    if deferred.len() >= self.limits.max_entries || !deferred.insert(path) {
                        return self.poison(io::Error::other("invalid mount deferred paths"));
                    }
                    Ok(())
                }
                Response::RetainedDirectory { path } => frames.retained(path),
                Response::Work { entries, bytes } => {
                    work_frames += 1;
                    if entries < previous.entries
                        || bytes < previous.bytes
                        || entries > self.limits.max_entries as u64
                        || bytes > self.limits.max_total_bytes
                        || work_frames
                            > self.limits.max_entries.saturating_mul(4).saturating_add(32)
                    {
                        return self.poison(io::Error::other("invalid mount work observation"));
                    }
                    previous = ObservedWork { entries, bytes };
                    if let Err(error) = self
                        .stream
                        .context
                        .as_ref()
                        .ok_or_else(|| io::Error::other("missing mount operation context"))
                        .and_then(|context| context.observe("scan", previous))
                        .and_then(|_| report(previous))
                    {
                        return self.poison_operation(error);
                    }
                    Ok(())
                }
                Response::Done => {
                    let (entries, skipped, retained) = match frames.finish() {
                        Ok(scan) => scan,
                        Err(error) => return self.poison(error),
                    };
                    let deferred: Vec<_> = deferred.into_iter().collect();
                    if let Err(error) = firemage_mount_types::ensure_deferred_paths(
                        &skipped,
                        &deferred,
                        self.limits.max_entries,
                    ) {
                        return self.poison(io::Error::other(error));
                    }
                    self.skipped = skipped;
                    self.deferred = deferred;
                    self.retained = retained;
                    self.issues = issues;
                    return Ok(entries);
                }
                _ => Err(io::Error::other("unexpected mount scan frame")),
            };
            if let Err(error) = result {
                return self.poison(error);
            }
        }
    }
}
