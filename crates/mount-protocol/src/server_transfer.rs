use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::{Endpoint, ObservedWork};
use firemage_mount_types::{Entry, EntryKind, RelativePath};
use std::io::{self, Read, Write};

pub(crate) fn read<T: Read + Write>(
    stream: &mut DeadlineIo<T>,
    endpoint: &mut dyn Endpoint,
    path: RelativePath,
    expected: Entry,
    context: crate::server_dispatch::RequestContext<'_>,
) -> io::Result<Response> {
    let crate::server_dispatch::RequestContext {
        id,
        epoch,
        version,
        limits,
    } = context;
    expected
        .ensure_valid(&path, limits.max_file_bytes)
        .map_err(io::Error::other)?;
    let EntryKind::File { size, .. } = expected.kind else {
        stream.failed = true;
        return Err(io::Error::other("mount read requires a regular file"));
    };
    if let Some(context) = &stream.context {
        context.observe(
            "read",
            ObservedWork {
                entries: 1,
                bytes: size,
            },
        )?;
    }
    let mut writer = ChunkWriter {
        stream,
        id,
        epoch,
        written: 0,
        limit: size,
        max_frame: limits.max_frame_bytes,
    };
    let result = endpoint.read(&path, &expected, &mut writer);
    let written = writer.written;
    if stream.failed || (version == LEGACY_VERSION && result.is_err()) {
        stream.failed = true;
        return result.map(|_| Response::Done);
    }
    write_frame(stream, id, epoch, Frame::End, limits.max_frame_bytes)?;
    result?;
    if written != size {
        stream.failed = true;
        return Err(io::Error::other("incomplete mount file read"));
    }
    Ok(Response::Done)
}
pub(crate) fn apply<T: Read + Write>(
    stream: &mut DeadlineIo<T>,
    endpoint: &mut dyn Endpoint,
    path: RelativePath,
    expected: Option<Entry>,
    desired: Entry,
    context: crate::server_dispatch::RequestContext<'_>,
) -> io::Result<Response> {
    let crate::server_dispatch::RequestContext {
        id,
        epoch,
        version,
        limits,
    } = context;
    desired
        .ensure_valid(&path, limits.max_file_bytes)
        .map_err(io::Error::other)?;
    let size = match desired.kind {
        EntryKind::File { size, .. } => size,
        _ => 0,
    };
    if let Some(context) = &stream.context {
        context.observe(
            "apply",
            ObservedWork {
                entries: 1,
                bytes: size,
            },
        )?;
    }
    let mut reader = ChunkReader {
        stream,
        id,
        epoch,
        pending: io::Cursor::new(Vec::new()),
        read: 0,
        limit: size,
        max_frame: limits.max_frame_bytes,
        ended: false,
    };
    // Metadata-only operations validate the empty payload before any mutation.
    if !matches!(desired.kind, EntryKind::File { .. })
        && (reader.read(&mut [0])? != 0 || !reader.ended)
    {
        reader.stream.failed = true;
        return Err(io::Error::other("non-file mount entry has a byte payload"));
    }
    let result = endpoint.apply(&path, expected.as_ref(), &desired, &mut reader);
    if reader.stream.failed || (version == LEGACY_VERSION && result.is_err()) {
        reader.stream.failed = true;
        return result.map(|entry| Response::Applied { entry });
    }
    // Even an early rejection consumes only this request, retaining frame alignment.
    if let Err(error) = io::copy(&mut reader, &mut io::sink()) {
        reader.stream.failed = true;
        return Err(error);
    }
    if !reader.ended || reader.read != size {
        reader.stream.failed = true;
        return Err(io::Error::other("incomplete mount apply payload"));
    }
    let entry = result?;
    entry
        .ensure_valid(&path, limits.max_file_bytes)
        .map_err(io::Error::other)?;
    if entry.kind != desired.kind || entry.hardlink != desired.hardlink {
        return Err(io::Error::other(
            "mount apply acknowledgment changed content",
        ));
    }
    Ok(Response::Applied { entry })
}
