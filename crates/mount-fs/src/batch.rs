mod flush;
mod prepared;
mod publish;
mod run;

use crate::{FilesystemEndpoint, sys};
use firemage_mount_sync::{BatchEntry, BatchInput, BatchOutcome, changed, ensure_batch};
use firemage_mount_types::RelativePath;
use std::{
    io,
    os::fd::{AsRawFd, OwnedFd},
};

pub(crate) struct ParentBarrier {
    directory: OwnedFd,
    identity: (libc::dev_t, libc::ino_t),
    first: RelativePath,
}

pub(crate) struct BatchStaging<'a> {
    pub barrier: &'a ParentBarrier,
    pub staging: &'a crate::staging::Staging,
}
struct Hooks<'a> {
    file_flush: &'a (dyn Fn(usize, i32) -> io::Result<()> + Sync),
    before_publish: &'a mut dyn FnMut(usize) -> io::Result<()>,
    #[cfg(feature = "benchmark-faults")]
    timing: Option<&'a crate::benchmark_timing::Recorder>,
}
impl ParentBarrier {
    pub(crate) fn ensure_parent(&self, directory: &OwnedFd) -> io::Result<()> {
        let current = sys::stat(directory.as_raw_fd())?;
        if self.identity != (current.st_dev, current.st_ino) {
            return Err(changed("mount batch parent changed"));
        }
        Ok(())
    }
    pub(crate) fn ensure_current(&self, root: &OwnedFd) -> io::Result<()> {
        let (current, _) = sys::parent(root, self.first.as_bytes())?;
        self.ensure_parent(&current)
    }
    fn finish(&self, root: &OwnedFd, flush: impl FnOnce(i32) -> io::Result<()>) -> io::Result<()> {
        self.ensure_current(root)?;
        flush(self.directory.as_raw_fd())?;
        self.ensure_current(root)
    }
}

impl FilesystemEndpoint {
    pub(crate) fn apply_entries(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
    ) -> io::Result<BatchOutcome> {
        self.apply_entries_with_flush(entries, input, sys::sync)
    }

    fn apply_entries_with_flush(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
        flush: impl FnOnce(i32) -> io::Result<()>,
    ) -> io::Result<BatchOutcome> {
        self.apply_entries_with_hooks(
            entries,
            input,
            &|_, fd| sys::sync(fd),
            &mut |_| Ok(()),
            flush,
        )
    }

    fn apply_entries_with_hooks(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
        file_flush: &(dyn Fn(usize, i32) -> io::Result<()> + Sync),
        before_publish: &mut dyn FnMut(usize) -> io::Result<()>,
        flush: impl FnOnce(i32) -> io::Result<()>,
    ) -> io::Result<BatchOutcome> {
        ensure_batch(entries, self.limits.max_file_bytes)?;
        #[cfg(feature = "benchmark-faults")]
        let timing = crate::benchmark_timing::Recorder::begin(entries.len());
        #[cfg(feature = "benchmark-faults")]
        let preflight = timing
            .as_ref()
            .map(|t| t.phase(crate::benchmark_timing::Phase::Preflight));
        for entry in entries {
            self.filters.ensure_visible(&entry.path, &entry.desired)?;
            self.ensure_expected(&entry.path, None)?;
        }
        let (directory, _) = sys::parent(&self.root, entries[0].path.as_bytes())?;
        let stat = sys::stat(directory.as_raw_fd())?;
        let barrier = ParentBarrier {
            directory,
            identity: (stat.st_dev, stat.st_ino),
            first: entries[0].path.clone(),
        };
        #[cfg(feature = "benchmark-faults")]
        drop(preflight);
        let result = (|| {
            if let Some(context) = &self.operation {
                context.checkpoint()?;
            }
            let reserved = {
                #[cfg(feature = "benchmark-faults")]
                let _phase = timing
                    .as_ref()
                    .map(|t| t.phase(crate::benchmark_timing::Phase::Reserve));
                prepared::PreparedBatch::reserve(barrier.directory.as_raw_fd(), entries.len())?
            };
            let committed = match reserved {
                Some(batch) => {
                    #[cfg(feature = "benchmark-faults")]
                    if let Some(timing) = &timing {
                        timing.prepared();
                    }
                    self.apply_prepared(
                        entries,
                        input,
                        &barrier,
                        batch,
                        Hooks {
                            file_flush,
                            before_publish,
                            #[cfg(feature = "benchmark-faults")]
                            timing: timing.as_ref(),
                        },
                    )?
                }
                None => {
                    #[cfg(feature = "benchmark-faults")]
                    if let Some(timing) = &timing {
                        timing.fallback();
                    }
                    #[cfg(feature = "benchmark-faults")]
                    let _phase = timing
                        .as_ref()
                        .map(|t| t.phase(crate::benchmark_timing::Phase::Fallback));
                    self.apply_single_slot(entries, input, &barrier)?
                }
            };
            if let Some(context) = &self.operation {
                context.checkpoint()?;
            }
            {
                #[cfg(feature = "benchmark-faults")]
                let _phase = timing
                    .as_ref()
                    .map(|t| t.phase(crate::benchmark_timing::Phase::ParentFinish));
                barrier.finish(&self.root, flush)?;
            }
            let outcome = BatchOutcome {
                entries: committed,
                parent_flushes: Some(1),
            };
            outcome.ensure_valid(entries, self.limits.max_file_bytes)?;
            #[cfg(feature = "benchmark-faults")]
            firemage_mount_sync::benchmark::checkpoint("batch-before-ack", None);
            #[cfg(feature = "benchmark-faults")]
            firemage_mount_sync::benchmark::checkpoint(
                "mutation-before-ack",
                Some(entries[0].path.as_bytes()),
            );
            if let Some(context) = &self.operation {
                context.checkpoint()?;
                context.record_destination_batch(entries.len(), 1);
            }
            Ok(outcome)
        })();
        if result.is_err() {
            #[cfg(feature = "benchmark-faults")]
            let _phase = timing
                .as_ref()
                .map(|t| t.phase(crate::benchmark_timing::Phase::ErrorParent));
            // Best-effort durability of a visible prefix never turns a failed batch into an ACK.
            let _ = sys::sync(barrier.directory.as_raw_fd());
        }
        #[cfg(feature = "benchmark-faults")]
        if result.is_ok()
            && let Some(timing) = &timing
        {
            timing.succeeded();
        }
        result.map_err(crate::races::observed)
    }
}

#[cfg(test)]
#[path = "tests/batch_tests.rs"]
mod tests;
