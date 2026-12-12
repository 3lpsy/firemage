use crate::{frame::*, *};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::io::{self, Read, Write};
impl<T: Read + Write + Send> RemoteEndpoint<T> {
    pub(super) fn observe_transfer(
        &mut self,
        label: &str,
        path: &RelativePath,
        entry: &Entry,
    ) -> io::Result<()> {
        match self
            .stream
            .context
            .as_ref()
            .ok_or_else(|| io::Error::other("missing mount operation context"))
            .and_then(|context| context.observe_entry(label, path, entry))
        {
            Ok(()) => Ok(()),
            Err(error) => self.poison_operation(error),
        }
    }
    pub(crate) fn read_entry(
        &mut self,
        path: &RelativePath,
        expected: &Entry,
        output: &mut dyn Write,
    ) -> io::Result<()> {
        expected
            .ensure_valid(path, self.limits.max_file_bytes)
            .map_err(io::Error::other)?;
        let EntryKind::File { size, .. } = expected.kind else {
            return Err(io::Error::other("mount read requires a regular file"));
        };
        self.request(Request::Read {
            path: path.clone(),
            expected: expected.clone(),
        })?;
        self.observe_transfer("read", path, expected)?;
        let mut reader = ChunkReader {
            stream: &mut self.stream,
            id: self.id,
            epoch: self.epoch,
            pending: io::Cursor::new(Vec::new()),
            read: 0,
            limit: size,
            max_frame: self.limits.max_frame_bytes,
            ended: false,
        };
        if let Err(error) = io::copy(&mut reader, output) {
            return self.poison_operation(error);
        }
        let read = reader.read;
        self.done()?;
        if read != size {
            return self.poison(io::Error::other("incomplete mount file read"));
        }
        Ok(())
    }
    pub(crate) fn apply_entry(
        &mut self,
        path: &RelativePath,
        expected: Option<&Entry>,
        desired: &Entry,
        input: &mut dyn Read,
    ) -> io::Result<Entry> {
        desired
            .ensure_valid(path, self.limits.max_file_bytes)
            .map_err(io::Error::other)?;
        let size = match desired.kind {
            EntryKind::File { size, .. } => size,
            _ => 0,
        };
        self.request(Request::Apply {
            path: path.clone(),
            expected: expected.cloned(),
            desired: desired.clone(),
        })?;
        self.observe_transfer("apply", path, desired)?;
        let mut writer = ChunkWriter {
            stream: &mut self.stream,
            id: self.id,
            epoch: self.epoch,
            written: 0,
            limit: size,
            max_frame: self.limits.max_frame_bytes,
        };
        if let Err(error) = io::copy(input, &mut writer) {
            return self.poison_operation(error);
        }
        if writer.written != size {
            return self.poison(io::Error::other("incomplete mount apply input"));
        }
        if let Err(error) = write_frame(
            &mut self.stream,
            self.id,
            self.epoch,
            Frame::End,
            self.limits.max_frame_bytes,
        ) {
            return self.poison(error);
        }
        match self.response()? {
            Response::Applied { entry } => {
                if let Err(error) = entry.ensure_valid(path, self.limits.max_file_bytes) {
                    return self.poison(io::Error::other(error));
                }
                if entry.kind != desired.kind || entry.hardlink != desired.hardlink {
                    return self.poison(io::Error::other(
                        "mount apply acknowledgment changed content",
                    ));
                }
                Ok(entry)
            }
            _ => self.poison(io::Error::other("expected mount apply acknowledgment")),
        }
    }
}
