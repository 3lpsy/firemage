use crate::{deadline::DeadlineIo, frame::*, server_dispatch::RequestContext, *};
use firemage_mount_sync::{BatchEntry, BatchInput, Endpoint, ensure_batch};
use firemage_mount_types::{Entry, EntryKind};
use std::io::{self, Read, Write};

pub(crate) fn apply<T: Read + Write>(
    stream: &mut DeadlineIo<T>,
    endpoint: &mut dyn Endpoint,
    entries: Vec<BatchEntry>,
    context: RequestContext<'_>,
) -> io::Result<Response> {
    if let Err(error) = ensure_batch(&entries, context.limits.max_file_bytes) {
        stream.failed = true;
        return Err(error);
    }
    let mut input = Input {
        stream,
        entries: &entries,
        context,
        next: 0,
    };
    let mut result = endpoint.apply_batch(&entries, &mut input);
    if result.is_ok() && input.next != entries.len() {
        result = Err(io::Error::other("mount batch endpoint omitted input"));
    }
    // Drain a valid rejected batch before replying; broken framing instead closes the session.
    if let Err(error) = input.drain() {
        input.stream.failed = true;
        return Err(error);
    }
    let outcome = result?;
    outcome.ensure_valid(&entries, context.limits.max_file_bytes)?;
    for (index, entry) in outcome.entries.into_iter().enumerate() {
        send(
            input.stream,
            context.id,
            context.epoch,
            &Response::BatchApplied { index, entry },
            context.limits.max_frame_bytes,
        )?;
    }
    Ok(Response::BatchDone {
        count: entries.len(),
        parent_flushes: outcome.parent_flushes,
    })
}

struct Input<'a, 'b, T> {
    stream: &'a mut DeadlineIo<T>,
    entries: &'a [BatchEntry],
    context: RequestContext<'b>,
    next: usize,
}
impl<T: Read + Write> Input<'_, '_, T> {
    fn drain(&mut self) -> io::Result<()> {
        while self.next < self.entries.len() {
            let entry = self.entries[self.next].desired.clone();
            self.with_reader(self.next, &mut |reader| {
                io::copy(reader, &mut io::sink())?;
                Ok(entry.clone())
            })?;
        }
        Ok(())
    }
}
impl<T: Read + Write> BatchInput for Input<'_, '_, T> {
    fn with_reader(
        &mut self,
        index: usize,
        consume: &mut dyn FnMut(&mut dyn Read) -> io::Result<Entry>,
    ) -> io::Result<Entry> {
        if index != self.next || index >= self.entries.len() || self.stream.failed {
            self.stream.failed = true;
            return Err(io::Error::other("unordered mount batch payload"));
        }
        let entry = &self.entries[index];
        let EntryKind::File { size, .. } = entry.desired.kind else {
            return Err(io::Error::other("mount batch contains a non-file entry"));
        };
        if let Some(context) = &self.stream.context {
            context.observe_entry("apply", &entry.path, &entry.desired)?;
        }
        let mut reader = Payload {
            reader: ChunkReader {
                stream: &mut *self.stream,
                id: self.context.id,
                epoch: self.context.epoch,
                pending: io::Cursor::new(Vec::new()),
                read: 0,
                limit: size,
                max_frame: self.context.limits.max_frame_bytes,
                ended: false,
            },
            failed: false,
        };
        let result = consume(&mut reader);
        if reader.failed {
            reader.reader.stream.failed = true;
            return Err(result
                .err()
                .unwrap_or_else(|| io::Error::other("invalid mount batch payload")));
        }
        if let Err(error) = io::copy(&mut reader, &mut io::sink()) {
            reader.reader.stream.failed = true;
            return Err(error);
        }
        if !reader.reader.ended || reader.reader.read != size {
            reader.reader.stream.failed = true;
            return Err(io::Error::other("incomplete mount batch payload"));
        }
        self.next += 1;
        result
    }
}

// Endpoint rejection permits draining, but a failed payload read has lost frame alignment.
struct Payload<'a, T> {
    reader: ChunkReader<'a, T>,
    failed: bool,
}
impl<T: Read> Read for Payload<'_, T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.failed {
            return Err(io::Error::other("mount batch payload is poisoned"));
        }
        self.reader.read(bytes).inspect_err(|_| self.failed = true)
    }
}

#[cfg(test)]
mod tests;
