use crate::{
    AttachmentDefinition, MAX_MOUNT_STATUS_BINDINGS, MAX_PUBLIC_MOUNT_STATUS_BYTES,
    MountAttachmentStatus, MountErrorCode, MountHealth, MountInitialState, MountProgressError,
    MountRunPhase, MountStartup, MountStatusAvailability, VmMountStatus,
};

/// Reject identities whose largest possible progress record would exceed the public frame.
pub fn ensure_mount_progress_capacity(attachments: &[AttachmentDefinition]) -> Result<(), String> {
    if attachments.len() > MAX_MOUNT_STATUS_BINDINGS {
        return Err("too many mount progress bindings".into());
    }
    let codes = [
        MountErrorCode::SourceUnavailable,
        MountErrorCode::SyncRetrying,
        MountErrorCode::BindingUnavailable,
        MountErrorCode::RestartRequired,
        MountErrorCode::Removed,
    ];
    let mut largest = None;
    for code in codes {
        let error = MountProgressError::new(code);
        let size = serde_json::to_vec(&error)
            .map_err(|error| error.to_string())?
            .len();
        if largest.as_ref().is_none_or(|(length, _)| size >= *length) {
            largest = Some((size, error));
        }
    }
    let (_, error) = largest.ok_or("no public mount error codes")?;
    let token = "ffffffff-ffff-ffff-ffff-ffffffffffff".to_owned();
    let status = VmMountStatus {
        availability: MountStatusAvailability::Unavailable,
        phase: MountRunPhase::Unavailable,
        run_token: Some(token.clone()),
        mounts: attachments
            .iter()
            .map(|attachment| MountAttachmentStatus {
                mount_id: attachment.mount_id.clone(),
                guest_path: attachment.guest_path.clone(),
                startup: MountStartup::Background,
                boot_startup: Some(MountStartup::Background),
                run_token: Some(token.clone()),
                binding_generation: Some(u64::MAX),
                initial: MountInitialState::Complete,
                health: MountHealth::Disconnected,
                completed_revision: Some(u64::MAX),
                completed_at_ms: Some(u64::MAX),
                error: Some(error.clone()),
            })
            .collect(),
    };
    status.ensure_valid()?;
    let length = serde_json::to_vec(&status)
        .map_err(|error| error.to_string())?
        .len();
    if length + std::mem::size_of::<u32>() > MAX_PUBLIC_MOUNT_STATUS_BYTES {
        return Err("mount identities exceed the public progress frame budget".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
