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
    let error = [
        MountErrorCode::SourceUnavailable,
        MountErrorCode::SyncRetrying,
        MountErrorCode::BindingUnavailable,
        MountErrorCode::RestartRequired,
        MountErrorCode::Removed,
    ]
    .into_iter()
    .map(MountProgressError::new)
    .max_by_key(|error| {
        serde_json::to_vec(error)
            .expect("fixed public error serializes")
            .len()
    })
    .expect("public errors are nonempty");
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
#[path = "tests/progress_capacity_tests.rs"]
mod tests;
