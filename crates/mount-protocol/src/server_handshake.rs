use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::Endpoint;
use firemage_mount_types::Limits;
use std::io::{self, Read, Write};

pub(crate) fn bind<T, F>(
    stream: &mut DeadlineIo<T>,
    envelope: Limits,
    bind: F,
) -> io::Result<(Box<dyn Endpoint>, Limits, u32, u64)>
where
    T: Read + Write,
    F: FnOnce(&str, u64) -> io::Result<(Box<dyn Endpoint>, Limits)>,
{
    let (id, epoch, frame) = read_frame(stream, envelope.max_frame_bytes)?;
    let Frame::Control(data) = frame else {
        return Err(io::Error::other("missing mount handshake"));
    };
    let Request::Hello {
        version,
        epoch: hello_epoch,
        attachment_id,
        max_frame_bytes,
        ordered_ignores,
    } = serde_json::from_slice(&data).map_err(io::Error::other)?
    else {
        return Err(io::Error::other("unsupported mount handshake"));
    };
    if id != 0
        || epoch == 0
        || epoch != hello_epoch
        || ![
            LEGACY_VERSION,
            PREVIOUS_VERSION,
            DIAGNOSTIC_VERSION,
            VERSION,
        ]
        .contains(&version)
        || attachment_id.is_empty()
        || attachment_id.len() > 128
        || !(4096..=1024 * 1024).contains(&max_frame_bytes)
    {
        return Err(io::Error::other("invalid mount handshake"));
    }
    stream.ensure_budget()?;
    let (endpoint, mut limits) = bind(&attachment_id, epoch)?;
    if (ordered_ignores && version != VERSION)
        || (endpoint.is_ordered_ignore_required() && !ordered_ignores)
    {
        return Err(firemage_mount_types::mount_upgrade_required());
    }
    limits.ensure_valid().map_err(io::Error::other)?;
    limits.max_frame_bytes = envelope
        .max_frame_bytes
        .min(max_frame_bytes)
        .min(limits.max_frame_bytes);
    send(
        stream,
        0,
        epoch,
        &Response::Hello {
            version,
            epoch,
            max_frame_bytes: limits.max_frame_bytes,
            identity: endpoint.tree_identity().map(str::to_owned),
            ordered_ignores,
        },
        limits.max_frame_bytes,
    )?;
    Ok((endpoint, limits, version, epoch))
}
