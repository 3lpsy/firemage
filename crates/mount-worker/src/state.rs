use crate::control::{self, Reply};
use firemage_mount_sync::Coordinator;
use firemage_mount_types::MountDefinition;
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::Path;

/// Opens stored state, answering initialization with the reason when it no longer fits.
pub(crate) fn open_coordinator(
    socket: &UnixDatagram,
    state: &Path,
    definition: &MountDefinition,
    pending_ignores: &[firemage_mount_types::MountFilter],
) -> io::Result<Coordinator> {
    let opened = Coordinator::open(state, definition.limits.clone(), definition.conflict_policy)
        .and_then(|mut coordinator| {
            if matches!(
                definition.source,
                firemage_mount_types::MountSource::S3 { .. }
            ) {
                coordinator.set_source_topology(firemage_mount_sync::SourceTopology::Objects);
            }
            for patterns in pending_ignores {
                coordinator.update_filters(patterns)?;
            }
            coordinator.update_filters(&definition.filter())?;
            Ok(coordinator)
        });
    if let Err(error) = &opened {
        let reason = format!("{error}; raise the mount limits if they were lowered");
        let _ = control::send(socket, &Reply::Error(reason), None);
    }
    opened
}
