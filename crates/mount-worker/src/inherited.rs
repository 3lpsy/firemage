#![allow(unsafe_code)]
use crate::{
    control::{self, Command, Reply},
    security,
    service::Service,
    source::TrackedSource,
    state::open_coordinator,
};
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::{Endpoint, FilteredEndpoint};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::fd::FromRawFd,
    os::unix::{ffi::OsStrExt, net::UnixDatagram},
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};
/// Only the early hidden host dispatch calls this with the inherited control descriptor.
pub fn run_inherited() -> io::Result<()> {
    for fd in [4, 5] {
        unsafe { libc::close(fd) };
    }
    // Pin the actual writer before confinement and before parsing any mount-controlled data.
    let writer = crate::WorkerCancellation::for_process(std::process::id())?;
    security::confine()?;
    security::ensure_isolated()?;
    let socket = unsafe { UnixDatagram::from_raw_fd(3) };
    let (command, fd) = control::receive(&socket)?;
    let Command::Initialize {
        definition,
        local_root,
        pending_ignores,
        audit_seconds,
    } = command
    else {
        return Err(io::Error::other("missing worker initialization"));
    };
    if fd.is_some() {
        return Err(io::Error::other("unexpected initialization descriptor"));
    }
    definition.ensure_valid().map_err(io::Error::other)?;
    let audit = firemage_mount_types::audit_interval(audit_seconds).map_err(io::Error::other)?;
    let coordinator =
        open_coordinator(&socket, Path::new("/state"), &definition, &pending_ignores)?;
    let source = if let Some(root) = local_root {
        Some(Box::new(
            FilesystemEndpoint::open(
                Path::new("/source"),
                definition.limits.clone(),
                definition.permissions.clone(),
            )?
            .with_link_root(Path::new(std::ffi::OsStr::from_bytes(&root)))?
            .with_filters(&definition.include, &definition.ignore)?
            .with_audit_interval(audit),
        ) as Box<dyn Endpoint>)
    } else {
        None
    };
    let source = source
        .map(|endpoint| {
            FilteredEndpoint::with_filters(endpoint, &definition.include, &definition.ignore)
                .map(|filtered| Box::new(filtered) as Box<dyn Endpoint>)
        })
        .transpose()?;
    let source_failed = Arc::new(AtomicBool::new(false));
    let source = source.map(|endpoint| {
        Box::new(TrackedSource {
            endpoint,
            failed: source_failed.clone(),
        }) as Box<dyn Endpoint>
    });
    let service = Service {
        actor: None,
        definition: *definition,
        source,
        attachments: BTreeMap::new(),
        coordinator,
        error: None,
        source_epoch: 0,
        source_failed,
        source_audit: std::time::Instant::now(),
        cursor: 0,
        source_pending: BTreeSet::new(),
    };
    control::send(&socket, &Reply::Done, Some(writer.as_raw_fd()))?;
    drop(writer);
    crate::service_loop::run(socket, service)
}
