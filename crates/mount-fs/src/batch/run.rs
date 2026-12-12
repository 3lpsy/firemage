use super::{BatchStaging, Hooks, ParentBarrier, prepared::PreparedBatch};
use crate::{FilesystemEndpoint, staging::Staging, sys};
use firemage_mount_sync::{BatchEntry, BatchInput, changed};
use firemage_mount_types::{Entry, EntryKind};
use std::{io, os::fd::AsRawFd};

impl FilesystemEndpoint {
    pub(super) fn apply_prepared(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
        barrier: &ParentBarrier,
        mut prepared: PreparedBatch,
        hooks: Hooks<'_>,
    ) -> io::Result<Vec<Entry>> {
        let mut committed = Vec::with_capacity(entries.len());
        #[cfg(feature = "benchmark-faults")]
        let prepare = hooks
            .timing
            .map(|t| t.phase(crate::benchmark_timing::Phase::Prepare));
        for (index, entry) in entries.iter().enumerate() {
            if let Some(context) = &self.operation {
                context.checkpoint()?;
            }
            let file = &mut prepared.files[index];
            committed.push(input.with_reader(index, &mut |reader| {
                self.ensure_expected(&entry.path, None)?;
                barrier.ensure_current(&self.root)?;
                self.prepare_payload(&mut file.file, &entry.desired, reader)?;
                let version = sys::stat(file.file.as_raw_fd())?;
                let EntryKind::File { size, digest } = entry.desired.kind else {
                    return Err(io::Error::other("mount batch contains a non-file entry"));
                };
                if version.st_mode & libc::S_IFMT != libc::S_IFREG
                    || version.st_nlink != 1
                    || u64::try_from(version.st_size).ok() != Some(size)
                {
                    return Err(changed("mount prepared file identity changed"));
                }
                file.version = Some((version, digest));
                Ok(self.committed_entry(&entry.desired))
            })?);
        }
        #[cfg(feature = "benchmark-faults")]
        drop(prepare);
        {
            #[cfg(feature = "benchmark-faults")]
            let _phase = hooks
                .timing
                .map(|t| t.phase(crate::benchmark_timing::Phase::Flush));
            super::flush::prepared(
                &prepared,
                self.operation.as_ref(),
                hooks.file_flush,
                #[cfg(feature = "benchmark-faults")]
                hooks.timing,
            )?;
        }
        let batch = BatchStaging {
            barrier,
            staging: &prepared.stage,
        };
        #[cfg(feature = "benchmark-faults")]
        let publish = hooks
            .timing
            .map(|t| t.phase(crate::benchmark_timing::Phase::Publish));
        for (index, entry) in entries.iter().enumerate() {
            (hooks.before_publish)(index)?;
            let file = &prepared.files[index];
            self.publish_batch_file(&entry.path, &batch, &file.slot, Some(file))?;
        }
        #[cfg(feature = "benchmark-faults")]
        drop(publish);
        prepared.cleanup()?;
        Ok(committed)
    }

    pub(super) fn apply_single_slot(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
        barrier: &ParentBarrier,
    ) -> io::Result<Vec<Entry>> {
        if let Some(context) = &self.operation {
            context.checkpoint()?;
        }
        let staging = Staging::create(barrier.directory.as_raw_fd())?;
        let batch = BatchStaging {
            barrier,
            staging: &staging,
        };
        let mut committed = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            if let Some(context) = &self.operation {
                context.checkpoint()?;
            }
            committed.push(input.with_reader(index, &mut |reader| {
                self.apply_entry_with_batch(
                    &entry.path,
                    None,
                    &entry.desired,
                    reader,
                    Some(&batch),
                )?;
                Ok(self.committed_entry(&entry.desired))
            })?);
        }
        drop(staging);
        Ok(committed)
    }
}
