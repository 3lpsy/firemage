use crate::{deadline::DeadlineIo, frame::*, *};
use firemage_mount_sync::OperationContext;
use firemage_mount_types::Limits;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

impl<T: Read + Write + Send> RemoteEndpoint<T> {
    pub fn connect(
        stream: T,
        attachment_id: String,
        epoch: u64,
        limits: Limits,
    ) -> io::Result<Self> {
        Self::connect_inner(stream, attachment_id, epoch, limits, None, None, false)
    }
    pub fn connect_with_timeout(
        stream: T,
        attachment_id: String,
        epoch: u64,
        limits: Limits,
        timeout: fn(&T, Option<Duration>) -> io::Result<()>,
    ) -> io::Result<Self> {
        Self::connect_inner(
            stream,
            attachment_id,
            epoch,
            limits,
            Some(timeout),
            None,
            false,
        )
    }
    pub fn connect_with_context(
        stream: T,
        attachment_id: String,
        epoch: u64,
        limits: Limits,
        timeout: fn(&T, Option<Duration>) -> io::Result<()>,
        context: Option<OperationContext>,
    ) -> io::Result<Self> {
        Self::connect_inner(
            stream,
            attachment_id,
            epoch,
            limits,
            Some(timeout),
            context,
            false,
        )
    }
    /// Negotiates changed filter semantics before any endpoint operation.
    pub fn connect_with_filters(
        stream: T,
        attachment_id: String,
        epoch: u64,
        limits: Limits,
        timeout: fn(&T, Option<Duration>) -> io::Result<()>,
        context: Option<OperationContext>,
        filters: &firemage_mount_types::MountFilter,
    ) -> io::Result<Self> {
        filters.ensure_valid().map_err(io::Error::other)?;
        Self::connect_inner(
            stream,
            attachment_id,
            epoch,
            limits,
            Some(timeout),
            context,
            filters.is_ordered_ignore_required(),
        )
    }
    fn connect_inner(
        stream: T,
        attachment_id: String,
        epoch: u64,
        mut limits: Limits,
        timeout: Option<crate::deadline::Timeout<T>>,
        context: Option<OperationContext>,
        ordered_ignores: bool,
    ) -> io::Result<Self> {
        limits.ensure_valid().map_err(io::Error::other)?;
        if attachment_id.is_empty() || attachment_id.len() > 128 || epoch == 0 {
            return Err(io::Error::other("invalid mount session binding"));
        }
        let mut stream = DeadlineIo {
            inner: stream,
            setter: timeout,
            timeout: None,
            deadline: Some(Instant::now() + Duration::from_secs(30)),
            context: context.clone(),
            failed: false,
            interrupted: None,
        };
        send(
            &mut stream,
            0,
            epoch,
            &Request::Hello {
                version: VERSION,
                epoch,
                attachment_id,
                max_frame_bytes: limits.max_frame_bytes,
                ordered_ignores,
            },
            limits.max_frame_bytes,
        )?;
        let reply = receive(&mut stream, 0, epoch, limits.max_frame_bytes).map_err(|error| {
            if ordered_ignores {
                firemage_mount_sync::endpoint_context(error,
                    "ordered mount ignore handshake failed; use the current guest helper or remote CLI")
            } else {
                error
            }
        })?;
        match reply {
            Response::Hello {
                version: VERSION,
                epoch: got,
                max_frame_bytes,
                identity,
                ordered_ignores: acknowledged,
            } if got == epoch
                && acknowledged == ordered_ignores
                && max_frame_bytes >= 4096
                && max_frame_bytes <= limits.max_frame_bytes
                && identity
                    .as_deref()
                    .is_none_or(firemage_mount_types::is_tree_identity) =>
            {
                limits.max_frame_bytes = max_frame_bytes;
                stream.deadline = None;
                Ok(Self {
                    stream,
                    epoch,
                    id: 0,
                    limits,
                    identity,
                    skipped: Vec::new(),
                    deferred: Vec::new(),
                    retained: Vec::new(),
                    issues: Vec::new(),
                    context,
                    ordered_ignores,
                })
            }
            Response::Hello {
                version: LEGACY_VERSION | PREVIOUS_VERSION | DIAGNOSTIC_VERSION,
                ..
            } => Err(firemage_mount_types::mount_upgrade_required()),
            Response::Hello { .. } if ordered_ignores => {
                Err(firemage_mount_sync::endpoint_context(
                    firemage_mount_types::mount_upgrade_required(),
                    "ordered mount ignore rules require the current guest helper or remote CLI",
                ))
            }
            _ => Err(io::Error::other(
                "mount handshake rejected; upgrade peer to protocol version 4",
            )),
        }
    }
}
