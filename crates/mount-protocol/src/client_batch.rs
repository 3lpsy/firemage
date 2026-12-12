use crate::{frame::*, *};
use firemage_mount_sync::{
    BatchEntry, BatchInput, BatchOutcome, apply_batch_sequential, ensure_batch,
};
use firemage_mount_types::EntryKind;
use std::io::{self, Read, Write};

impl<T: Read + Write + Send> RemoteEndpoint<T> {
    pub(crate) fn apply_entries(
        &mut self,
        entries: &[BatchEntry],
        input: &mut dyn BatchInput,
    ) -> io::Result<BatchOutcome> {
        ensure_batch(entries, self.limits.max_file_bytes)?;
        let request = Request::ApplyBatch {
            entries: entries.to_vec(),
        };
        if serde_json::to_vec(&request)
            .map_err(io::Error::other)?
            .len()
            > MAX_CONTROL.min(self.limits.max_frame_bytes)
        {
            return apply_batch_sequential(self, entries, input);
        }
        self.request(request)?;
        for (index, entry) in entries.iter().enumerate() {
            self.observe_transfer("apply", &entry.path, &entry.desired)?;
            let EntryKind::File { size, .. } = entry.desired.kind else {
                return Err(io::Error::other("mount batch contains a non-file entry"));
            };
            let result = input.with_reader(index, &mut |reader| {
                let mut writer = ChunkWriter {
                    stream: &mut self.stream,
                    id: self.id,
                    epoch: self.epoch,
                    written: 0,
                    limit: size,
                    max_frame: self.limits.max_frame_bytes,
                };
                io::copy(reader, &mut writer)?;
                if writer.written != size {
                    return Err(io::Error::other("incomplete mount batch input"));
                }
                write_frame(
                    &mut self.stream,
                    self.id,
                    self.epoch,
                    Frame::End,
                    self.limits.max_frame_bytes,
                )?;
                Ok(entry.desired.clone())
            });
            if let Err(error) = result {
                return self.poison_operation(error);
            }
        }
        let mut committed = Vec::with_capacity(entries.len());
        for index in 0..entries.len() {
            let response = match self.response() {
                Ok(response) => response,
                Err(error) if index == 0 => return Err(error),
                Err(error) => return self.poison_operation(error),
            };
            match response {
                Response::BatchApplied { index: got, entry } if got == index => {
                    committed.push(entry)
                }
                _ => return self.poison(io::Error::other("unordered mount batch acknowledgment")),
            }
        }
        let response = match self.response() {
            Ok(response) => response,
            Err(error) => return self.poison_operation(error),
        };
        let parent_flushes = match response {
            Response::BatchDone {
                count,
                parent_flushes,
            } if count == entries.len() => parent_flushes,
            _ => return self.poison(io::Error::other("incomplete mount batch acknowledgment")),
        };
        let outcome = BatchOutcome {
            entries: committed,
            parent_flushes,
        };
        if let Err(error) = outcome.ensure_valid(entries, self.limits.max_file_bytes) {
            return self.poison(error);
        }
        if let Some(flushes) = parent_flushes
            && let Some(context) = &self.stream.context
        {
            context.record_destination_batch(entries.len(), flushes);
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests;
